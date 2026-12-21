use crate::platform_runtime::{
    chosen::{Choice, Chooser, OpenChoice},
    FileGrantCapability, Pending, PlatformRuntime,
};
use musebench_platform::services::{FileFilter, FilePurpose, PlatformError};
use std::fs::File;

enum FollowupImage {}
impl OpenChoice for FollowupImage {
    type Target = File;
    const PURPOSE: FilePurpose = FilePurpose::CodeImage;
    const OWNER: &'static str = "ordinary-followup-image";
    fn filters() -> Vec<FileFilter> {
        vec![FileFilter {
            name: "PNG, JPEG or WebP image".into(),
            extensions: ["png", "jpg", "jpeg", "webp"]
                .into_iter()
                .map(str::to_owned)
                .collect(),
        }]
    }
    fn consume(
        runtime: &PlatformRuntime,
        grant: FileGrantCapability,
    ) -> Result<Pending<Result<File, PlatformError>>, PlatformError> {
        runtime.consume_code_image(grant)
    }
}
impl Owners {
    pub(super) fn saved_until(
        &self,
        deadline: Instant,
    ) -> Result<std::sync::MutexGuard<'_, OrdinaryMspSession>, ColdComposerError> {
        lock_primary_media_owner(&self.saved, deadline, || true)
    }
}

// Wait off the UI thread, but include owner contention in the same deadline
// as the operation and stop waiting when a file grant is no longer current.
fn lock_primary_media_owner<'a, T>(
    owner: &'a std::sync::Mutex<T>,
    until: Instant,
    current: impl Fn() -> bool,
) -> Result<std::sync::MutexGuard<'a, T>, ColdComposerError> {
    loop {
        if Instant::now() >= until || !current() {
            return Err(ColdComposerError::Stale);
        }
        match owner.try_lock() {
            Ok(guard) if Instant::now() < until && current() => return Ok(guard),
            Ok(_) => return Err(ColdComposerError::Stale),
            Err(std::sync::TryLockError::Poisoned(_)) => return Err(ColdComposerError::Unknown),
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(Duration::from_millis(10).min(until.saturating_duration_since(Instant::now())));
            }
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn primary_media_lock_rechecks_grant_after_acquisition() {
    let owner = std::sync::Mutex::new(());
    let current = std::cell::Cell::new(true);
    assert!(matches!(
        lock_primary_media_owner(&owner, Instant::now() + Duration::from_secs(1), || current.replace(false)),
        Err(ColdComposerError::Stale)
    ));
    assert!(owner.try_lock().is_ok());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn primary_media_lock_stops_on_deadline_and_cancel() {
    let owner = std::sync::Mutex::new(());
    let _held = owner.lock().unwrap();
    assert!(matches!(lock_primary_media_owner(&owner, Instant::now(), || true), Err(ColdComposerError::Stale)));
    assert!(matches!(lock_primary_media_owner(&owner, Instant::now() + Duration::from_secs(1), || false), Err(ColdComposerError::Stale)));
}

#[derive(Clone, Copy)]
enum MediaAction { AddImage, RemoveImage, RemoveBrowserNote }

fn same_attachment_review<T>(expected: &Arc<T>, current: &Arc<T>) -> bool {
    Arc::ptr_eq(expected, current)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn attachment_result_cannot_replace_a_newer_review() {
    let old = Arc::new(1);
    assert!(same_attachment_review(&old, &old.clone()));
    assert!(!same_attachment_review(&old, &Arc::new(1)));
}

fn unsupported_media_message(action: MediaAction) -> &'static str {
    match action {
        MediaAction::AddImage => "The image could not be attached. Choose a distinct PNG, JPEG or WebP image up to 8 MB and try again.",
        MediaAction::RemoveImage => "The image could not be removed. Reopen the saved follow-up and review its attachments.",
        MediaAction::RemoveBrowserNote => "The browser note could not be removed. Reopen the saved follow-up and review its attachments.",
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn media_failure_guidance_matches_the_requested_action() {
    assert!(unsupported_media_message(MediaAction::AddImage).contains("Choose a distinct"));
    assert!(unsupported_media_message(MediaAction::RemoveImage).contains("image could not be removed"));
    assert!(unsupported_media_message(MediaAction::RemoveBrowserNote).contains("browser note could not be removed"));
}

struct Removal {
    saved: Arc<PrimaryDraftReview>,
    index: usize,
    id: String,
    image: bool,
}
impl OrdinaryStartupView {
    fn primary_attachment_controls(
        &self,
        mut out: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let cli = &self.local_cli;
        let Some(e) = &cli.live.primary.editor else {
            return out;
        };
        let disabled = disabled || e.input.read(cx).value().as_ref() != e.saved.text();
        if let Some(removal) = cli
            .live
            .primary
            .removal
            .as_ref()
            .filter(|r| Arc::ptr_eq(&r.saved, &e.saved))
        {
            let noun = if removal.image {
                "image"
            } else {
                "browser note"
            };
            out = out
                .child(format!("Remove this {noun} from the saved draft?"))
                .child(
                    Button::new("ordinary.primary.media.confirm")
                        .label(format!("Remove {noun} from draft"))
                        .on_activate(
                            disabled,
                            cx.listener(|v, _, w, cx| v.remove_primary_attachment(w, cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.primary.media.cancel")
                        .label("Keep attachment")
                        .on_activate(
                            disabled,
                            cx.listener(|v, _, _, cx| {
                                v.local_cli.live.primary.removal = None;
                                cx.notify();
                            }),
                        ),
                );
            return out;
        }
        out = out.child(
            Button::new("ordinary.primary.media.choose")
                .label("Attach image to follow-up")
                .on_activate(
                    disabled || e.saved.image_names().count() >= 4,
                    cx.listener(|v, _, w, cx| v.pick_primary_image(w, cx)),
                ),
        );
        if e.saved.image_names().next().is_some() {
            out = out.child("These are saved attachment names. Stored image data is checked when you review the follow-up; if it is unavailable, remove the attachment and attach the image again.");
        }
        for (index, (id, name)) in e.saved.image_ids().zip(e.saved.image_names()).enumerate() {
            out = out
                .child(format!("Attached image · {name}"))
                .child(self.primary_remove_control(e, index, id, true, disabled, cx));
        }
        for (index, (id, page, note)) in e.saved.browser_notes().enumerate() {
            out = out
                .child(format!("Browser note · {page}"))
                .child(note.to_owned())
                .child(self.primary_remove_control(e, index, id, false, disabled, cx));
        }
        out
    }
    fn primary_remove_control(
        &self,
        e: &Editor,
        index: usize,
        id: &str,
        image: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let saved = e.saved.clone();
        let id = id.to_owned();
        let noun = if image { "image" } else { "browser note" };
        Button::new(SharedString::from(format!(
            "ordinary.primary.media.remove.{noun}.{index}"
        )))
        .label(format!("Remove {noun} {}", index + 1))
        .on_activate(
            disabled,
            cx.listener(move |v, _, _, cx| {
                let ui = &mut v.local_cli.live.primary;
                if ui
                    .editor
                    .as_ref()
                    .is_some_and(|e| Arc::ptr_eq(&e.saved, &saved))
                {
                    ui.review = None;
                    ui.removal = Some(Removal {
                        saved: saved.clone(),
                        index,
                        id: id.clone(),
                        image,
                    });
                    cx.notify();
                }
            }),
        )
    }
    fn primary_media_owner(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<(Owners, Arc<PrimaryDraftReview>, u64)> {
        let cli = &mut self.local_cli;
        if cli.running
            || cli.live.primary.uncertain
            || self.navigation.writing
            || self.closing
            || cli.live.primary.dirty(cx)
            || cli.live.primary.composing(w, cx)
        {
            return None;
        }
        let owner = cli.live.owners.clone()?;
        if owner.needs_recovery || owner.owned_turn.is_some() {
            return None;
        }
        let saved = cli.live.primary.editor.as_ref()?.saved.clone();
        cli.live.primary.review = None;
        Some((owner, saved, cli.attempt))
    }
    fn primary_media_result(
        &mut self,
        attempt: u64,
        expected: &Arc<PrimaryDraftReview>,
        action: MediaAction,
        result: Result<Option<PrimaryDraftReview>, ColdComposerError>,
        cx: &mut Context<Self>,
    ) {
        let Some(cli) = self.connection_runtime_mut(attempt) else {
            return;
        };
        cli.running = false;
        if !cli.live.primary.editor.as_ref().is_some_and(|editor| same_attachment_review(expected, &editor.saved)) {
            cli.notice = "The attachment result belongs to an earlier draft. Reopen that saved follow-up to check its attachments.".into();
            cx.notify();
            return;
        }
        cli.live.primary.removal = None;
        cli.notice = match result {
            Ok(Some(next)) => {
                if let Some(e) = &mut cli.live.primary.editor {
                    e.files=None;
                    e.saved = Arc::new(next);
                }
                "Saved follow-up attachments updated."
            }
            Ok(None) => "Image selection cancelled.",
            Err(ColdComposerError::Unsupported) => unsupported_media_message(action),
            Err(ColdComposerError::Stale) => {
                "The selected chat or draft changed. Reopen the follow-up editor."
            }
            Err(ColdComposerError::Unknown) => {
                cli.live.primary.uncertain = true;
                "The attachment change could not be confirmed. Reopen the saved session."
            }
        }
        .into();
        cx.notify();
    }
    fn remove_primary_attachment(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((owner, review, attempt)) = self.primary_media_owner(w, cx) else {
            return;
        };
        let Some(r) = self
            .local_cli
            .live
            .primary
            .removal
            .take()
            .filter(|r| Arc::ptr_eq(&r.saved, &review))
        else {
            return;
        };
        let action = if r.image { MediaAction::RemoveImage } else { MediaAction::RemoveBrowserNote };
        let expected = review.clone();
        self.local_cli.running = true;
        let job = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(15);
            let mut saved = lock_primary_media_owner(&owner.saved, until, || true)?;
            if r.image {
                saved.remove_primary_image(&owner.peer, &review, r.index, &r.id, until)
            } else {
                saved.remove_primary_annotation(&owner.peer, &review, r.index, &r.id, until)
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                v.primary_media_result(attempt, &expected, action, result.map(Some), cx)
            });
        })
        .detach();
        cx.notify();
    }
    fn pick_primary_image(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some((owner, review, attempt)) = self.primary_media_owner(w, cx) else {
            return;
        };
        if review.image_names().count() >= 4 {
            return;
        }
        let Ok(mut chooser) = Chooser::<FollowupImage>::open(w, cx) else {
            self.local_cli.notice = "The Windows image chooser could not open.".into();
            cx.notify();
            return;
        };
        self.local_cli.running = true;
        self.local_cli.notice = "Choose a PNG, JPEG or WebP image for the saved follow-up.".into();
        let selected = self.selected.clone();
        cx.spawn_in(w, async move |this, cx| {
            let mut result = Ok(None);
            loop {
                let step = this.update_in(cx, |v, w, cx| {
                    let active = !v.closing
                        && v.selected == selected
                        && v.saved.sidebar.active == selected
                        && v.local_cli.attempt == attempt
                        && v.local_cli
                            .live
                            .primary
                            .editor
                            .as_ref()
                            .is_some_and(|e| Arc::ptr_eq(&e.saved, &review));
                    chooser.poll(active, w, cx)
                });
                match step {
                    Ok(Choice::Selected(file, grant)) => {
                        let owner = owner.clone();
                        let review = review.clone();
                        result = cx
                            .background_executor()
                            .spawn(async move {
                                let name =
                                    crate::native_file_name::import_file_name(&file, "codeImage")
                                        .map_err(|_| ColdComposerError::Unsupported)?;
                                let until = Instant::now() + Duration::from_secs(20);
                                let mut session = lock_primary_media_owner(&owner.saved, until, || grant.is_current())?;
                                session
                                    .attach_primary_image(
                                        &owner.peer,
                                        &review,
                                        file,
                                        &name,
                                        || grant.is_current(),
                                        until,
                                    )
                                    .map(Some)
                            })
                            .await;
                        chooser.finish();
                    }
                    Ok(Choice::Closed) | Err(_) => break,
                    Ok(Choice::Cancelled) if chooser.failed() => {
                        result = Err(ColdComposerError::Unsupported)
                    }
                    Ok(Choice::Pending | Choice::Cancelled) => (),
                }
                cx.background_executor()
                    .timer(Duration::from_millis(30))
                    .await;
            }
            let _ = this.update(cx, |v, cx| v.primary_media_result(attempt, &review, MediaAction::AddImage, result, cx));
        })
        .detach();
        cx.notify();
    }
}
