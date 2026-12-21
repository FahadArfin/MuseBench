use super::*;
use musebench_core::document_comments::FileComment;
use musebench_platform::ordinary_profile::{DocumentCommentSource, OrdinaryProjectDocuments};
use std::sync::{Arc,Mutex};

fn lock_document_feedback<T>(folder:&Mutex<T>)->Result<std::sync::MutexGuard<'_,T>,ColdComposerError> {
    folder.try_lock().map_err(|_| ColdComposerError::Stale)
}

enum Feedback {
    Comments(Vec<FileComment>),
    Excerpt(u32, String),
}

impl OrdinaryStartupView {
    pub(in super::super) fn save_reviewed_file_comments(
        &mut self,
        serial: u64,
        sha: String,
        folder: Arc<Mutex<OrdinaryProjectDocuments>>,
        source: Arc<DocumentCommentSource>,
        comments: Vec<FileComment>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.save_reviewed_document_feedback(serial, sha, folder, source, Feedback::Comments(comments), w, cx);
    }
    pub(in super::super) fn save_reviewed_file_excerpt(
        &mut self, serial: u64, sha: String, folder: Arc<Mutex<OrdinaryProjectDocuments>>,
        source: Arc<DocumentCommentSource>, page: u32, quote: String,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        self.save_reviewed_document_feedback(serial, sha, folder, source, Feedback::Excerpt(page, quote), w, cx);
    }
    fn save_reviewed_document_feedback(
        &mut self, serial: u64, sha: String, folder: Arc<Mutex<OrdinaryProjectDocuments>>,
        source: Arc<DocumentCommentSource>, feedback: Feedback,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.document_draft_busy()
            || self.composer.close_review
            || !self.composer.preview_ready(&self.selected)
            || self
                .composer
                .input
                .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
        {
            self.file_feedback_finished(
                serial,
                false,
                "Finish the active draft operation before attaching file feedback.",
                cx,
            );
            return;
        }
        let Some(mut owner) = self.composer.owner.take() else {
            self.file_feedback_finished(serial, false, "Reopen the selected draft to attach this reference.", cx);
            return;
        };
        let is_excerpt = matches!(&feedback, Feedback::Excerpt(..));
        let draft = self.composer.input.read(cx).value().to_string();
        let mode = self.composer.mode.clone();
        let owners = self.navigation_owners();
        let selected = self.selected.clone();
        let profile = self.saved.profile.clone();
        self.composer.state = State::Saving;
        let job = cx.background_executor().spawn(async move {
            let result = lock_document_feedback(&folder)
                .and_then(|folder| match &feedback {
                    Feedback::Excerpt(page, quote) => folder.attach_file_excerpt(
                        &mut owner, &source, &sha, *page, quote, &draft, &mode, &owners,
                        Instant::now() + Duration::from_secs(12),
                    ),
                    Feedback::Comments(comments) => folder.attach_file_comments(
                        &mut owner,
                        &source,
                        &sha,
                        comments,
                        &draft,
                        &mode,
                        &owners,
                        Instant::now() + Duration::from_secs(12),
                    )
                });
            (owner, result)
        });
        cx.spawn_in(w,async move|this,cx|{
            let (owner,result)=job.await;
            let _=this.update_in(cx,|this,w,cx|{
                if this.composer.state != State::Saving || this.composer.bound != selected
                    || !Arc::ptr_eq(&profile, &this.saved.profile) {
                    this.file_feedback_finished(serial, false, "The draft changed. Reopen the file to check the saved reference.", cx);
                    return;
                }
                let message=match result{
                    Ok(())=>{
                        this.accept_saved_draft(owner,w,cx);
                        if is_excerpt { "Selected text added to your prompt." } else { "Comments added to your prompt." }
                    }
                    Err(ColdComposerError::Unknown)=>{this.composer.state=State::Unknown;this.composer.status="The draft save is unconfirmed. Reopen to check the saved prompt.".into();"The save is unconfirmed. Reopen the workspace to check the draft."}
                    Err(_)=>{this.composer.owner=Some(owner);this.composer.state=State::Ready;"The file, chat or draft changed, or the reference exceeds the draft limit. Reopen the file or shorten the selection."}
                };
                this.file_feedback_finished(serial,result.is_ok() && !is_excerpt,message,cx);
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod feedback_lock_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn document_feedback_lock_fails_closed_on_contention() {
        let folder=Mutex::new(());
        let held=folder.lock().unwrap();
        assert!(matches!(lock_document_feedback(&folder),Err(ColdComposerError::Stale)));
        drop(held);
        assert!(lock_document_feedback(&folder).is_ok());
    }
}
