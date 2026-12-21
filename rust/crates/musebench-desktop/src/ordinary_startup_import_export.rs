//! Local export of a reviewed imported conversation. Review only aggregate
//! disclosure and digest, then recapture the exact selected copy before the
//! Windows save grant is requested.
use super::*;
use crate::platform_runtime::{NativeModalUi, PlatformRuntime, RuntimeReply};
use musebench_platform::{
    ordinary_profile::OrdinaryProfile,
    services::{FileFilter, FilePurpose, PlatformOutcome, PlatformRequest},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Archive,
    RetainedFiles,
    Markdown,
}
impl Kind {
    fn label(self) -> &'static str {
        match self { Self::Archive | Self::RetainedFiles => "ZIP", Self::Markdown => "Markdown" }
    }
    fn extension(self) -> &'static str {
        match self { Self::Archive | Self::RetainedFiles => "zip", Self::Markdown => "md" }
    }
}
pub(super) enum State {
    Preparing(Kind),
    Review(Review),
    Saving(Kind),
}

impl State {
    pub(super) fn busy(&self) -> bool {
        matches!(self, Self::Preparing(_) | Self::Saving(_))
    }
    fn kind(&self) -> Kind {
        match self {
            Self::Preparing(kind) | Self::Saving(kind) => *kind,
            Self::Review(review) => review.kind,
        }
    }
}

pub(super) struct Review {
    catalog: Arc<SavedImports>,
    index: usize,
    kind: Kind,
    digest: String,
    summary: String,
    bytes: usize,
    expires: Instant,
}

impl OrdinaryStartupView {
    fn export_selection(&self, kind: Kind) -> Option<(Arc<SavedImports>, usize)> {
        let catalog = self.imports.catalog.as_ref()?;
        let index = self.imports.reading.as_ref()?.card();
        let card = catalog.items().get(index)?;
        let eligible = match kind {
            Kind::Archive => card.archive.is_some(),
            Kind::Markdown => card.archive.is_none(),
            Kind::RetainedFiles => card.archive.is_none() && !card.simulation
                && card.attachment_count > 0
                && matches!(card.format.as_str(), "ChatGPT" | "Claude" | "MuseBench"),
        };
        eligible.then(|| (catalog.clone(), index))
    }

    fn export_current(
        &self, generation: u64, profile: &Arc<OrdinaryProfile>,
        catalog: &Arc<SavedImports>, index: usize, kind: Kind,
    ) -> bool {
        self.section == Section::Imports && !self.closing && !self.opening
            && !self.import_review.open() && !self.imports.pending && self.imports.removal.is_none()
            && self.imports.generation == generation
            && Arc::ptr_eq(profile, &self.saved.profile)
            && self.export_selection(kind).is_some_and(|(current, chosen)| {
                chosen == index && Arc::ptr_eq(&current, catalog)
            })
    }

    pub(super) fn import_export_button(
        &self, panel: Stateful<Div>, cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let generation = self.imports.generation;
        let mut panel = panel;
        for (kind, id, label) in [
            (Kind::Archive, "ordinary.imports.archive.review", "Review imported conversation ZIP…"),
            (Kind::Markdown, "ordinary.imports.markdown.review", "Review whole imported conversation as Markdown…"),
            (Kind::RetainedFiles, "ordinary.imports.retained.review", "Review retained files and conversation ZIP…"),
        ] {
            let Some((catalog, index)) = self.export_selection(kind) else { continue; };
            panel = panel.child(Button::new(id).label(label)
                .on_activate(self.busy() || !self.imports_current(generation),
                    cx.listener(move |view, _, w, cx| view.review_import_export(generation, kind, &catalog, index, w, cx))));
        }
        panel
    }

    fn review_import_export(&mut self, generation: u64, kind: Kind, expected_catalog: &Arc<SavedImports>, expected_index: usize, w: &mut Window, cx: &mut Context<Self>) {
        if !self.imports_current(generation) || self.busy() { return; }
        let Some((catalog, index)) = self.export_selection(kind) else { return; };
        if index != expected_index || !Arc::ptr_eq(&catalog, expected_catalog) { return; }
        let profile = self.saved.profile.clone();
        let source = catalog.clone();
        self.imports.generation = self.imports.generation.wrapping_add(1);
        let generation = self.imports.generation;
        self.imports.export = Some(State::Preparing(kind));
        self.imports.notice.clear();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(30);
            let archive = match kind {
                Kind::Archive => source.review_image_archive(index, deadline),
                Kind::RetainedFiles => source.review_retained_files(index, deadline),
                Kind::Markdown => source.review_markdown(index, deadline),
            }?;
            Ok::<_, musebench_platform::ordinary_profile::ProfileError>((
                archive.digest().to_owned(), archive.summary().to_owned(), archive.bytes(),
            ))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.imports.generation != generation || !matches!(v.imports.export, Some(State::Preparing(current)) if current == kind) {
                    return;
                }
                let current = v.export_current(generation, &profile, &catalog, index, kind);
                v.imports.export = None;
                if !current {
                    v.imports.leave();
                } else {
                    match result {
                        Ok((digest, summary, bytes)) => {
                            v.imports.export = Some(State::Review(Review {
                                catalog, index, kind, digest, summary, bytes,
                                expires: Instant::now() + Duration::from_secs(300),
                            }));
                        }
                        Err(_) => v.imports.notice = match kind {
                            Kind::Archive | Kind::RetainedFiles => "Could not verify a complete export. Keep the original archive. Messages with more than four images cannot be transferred safely. Otherwise refresh the library and try again.",
                            Kind::Markdown => "Could not verify the imported conversation or fit the Markdown export limits. Refresh the library and review again.",
                        }.into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn save_import_export(&mut self, generation: u64, expected_kind: Kind, expected_digest: &str, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.section != Section::Imports || self.closing || self.opening
            || self.imports.generation != generation || self.import_review.open() || self.imports.pending
        {
            return;
        }
        if !self.imports.export.as_ref().is_some_and(|state| matches!(state,
            State::Review(review) if review.kind == expected_kind && review.digest == expected_digest)) { return; }
        let Some(State::Review(review)) = self.imports.export.take() else { return; };
        let profile = self.saved.profile.clone();
        let kind = review.kind;
        if Instant::now() >= review.expires
            || !self.export_current(generation, &profile, &review.catalog, review.index, kind) {
            self.imports.notice = "The export review changed or expired. Review it again before saving.".into();
            cx.notify();
            return;
        }
        let hwnd = match w.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => {
                self.imports.export = Some(State::Review(review));
                self.imports.notice = "The Windows save dialog is unavailable. Your export review is still open.".into();
                cx.notify();
                return;
            }
        };
        self.imports.generation = self.imports.generation.wrapping_add(1);
        let generation = self.imports.generation;
        self.imports.export = Some(State::Saving(kind));
        self.imports.notice = format!("Checking the reviewed imported conversation {}…", kind.label());
        let catalog = review.catalog.clone();
        let index = review.index;
        let source = catalog.clone();
        let deadline = review.expires.min(Instant::now() + Duration::from_secs(30));
        let job = cx.background_executor().spawn(async move {
            match kind {
                Kind::Archive => source.review_image_archive(index, deadline),
                Kind::RetainedFiles => source.review_retained_files(index, deadline),
                Kind::Markdown => source.review_markdown(index, deadline),
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let finish = |notice: String, this: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let _ = this.update(cx, |v, cx| {
                    if v.imports.generation == generation && matches!(v.imports.export, Some(State::Saving(current)) if current == kind) {
                        let same_owner = v.export_current(generation, &profile, &catalog, index, kind);
                        v.imports.export = None;
                        if same_owner { v.imports.notice = notice; } else { v.imports.leave(); }
                        cx.notify();
                    }
                });
            };
            let current = |this: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                Instant::now() < review.expires && this.update(cx, |v, _| {
                    matches!(v.imports.export, Some(State::Saving(current)) if current == kind)
                        && v.export_current(generation, &profile, &catalog, index, kind)
                }).unwrap_or(false)
            };
            let Ok(body) = job.await else {
                finish("The imported copy or its saved attachments changed. Review again.".into(), &this, cx);
                return;
            };
            if body.digest() != review.digest || body.summary() != review.summary || body.bytes() != review.bytes
                || !current(&this, cx) {
                finish("The reviewed export changed or expired. Review again.".into(), &this, cx);
                return;
            }

            static NEXT: AtomicU64 = AtomicU64::new(1);
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let Ok(mut runtime) = PlatformRuntime::new(hwnd, serial, format!("imported-chat-export-{serial}")) else {
                finish("The Windows save dialog is unavailable.".into(), &this, cx);
                return;
            };
            let request = PlatformRequest::PickSave {
                purpose: FilePurpose::ImportedTranscript,
                suggested_name: format!("MuseBench-imported-conversation.{}", kind.extension()),
                filters: vec![FileFilter {
                    name: format!("MuseBench conversation {}", kind.label()), extensions: vec![kind.extension().into()],
                }],
            };
            let opened = this.update_in(cx, |v, w, cx| {
                if Instant::now() >= review.expires || !matches!(v.imports.export, Some(State::Saving(current)) if current == kind)
                    || !v.export_current(generation, &profile, &catalog, index, kind) {
                    return Err(musebench_platform::services::PlatformError::Denied);
                }
                v.imports.notice = format!("Choose a new {} filename for the reviewed imported conversation.", kind.label());
                cx.notify();
                NativeModalUi::begin(&mut runtime, request, 1, w, cx, None)
            });
            let Ok(Ok(modal)) = opened else {
                runtime.revoke();
                finish("The Windows save dialog could not open.".into(), &this, cx);
                return;
            };
            let (accepted, reply) = loop {
                let valid = current(&this, cx);
                if !valid { let _ = runtime.set_document_epoch(2); }
                match modal.request.reply.poll() {
                    Ok(None) => cx.background_executor().timer(Duration::from_millis(40)).await,
                    r => break (valid, r),
                }
            };
            let restored = this.update_in(cx, |_, w, cx| {
                modal.finish(&mut runtime, if accepted { 1 } else { 2 }, w, cx)
            }).is_ok_and(|r| r.is_ok_and(|m| m.current));
            // A cancelled picker has not created an output. Preserve the reviewed
            // export while its owner and expiry are still valid, so the user can
            // choose another destination without repeating the review.
            if accepted && restored && current(&this, cx)
                && matches!(&reply, Ok(Some(PlatformOutcome::Cancelled)))
            {
                runtime.revoke();
                while matches!(runtime.poll_closed(), Ok(false)) {
                    cx.background_executor().timer(Duration::from_millis(35)).await;
                }
                let _ = this.update(cx, |v, cx| {
                    if Instant::now() < review.expires
                        && matches!(v.imports.export, Some(State::Saving(current)) if current == kind)
                        && v.export_current(generation, &profile, &catalog, index, kind)
                    {
                        v.imports.export = Some(State::Review(review));
                        v.imports.notice = "Save cancelled. Your export review is still open.".into();
                        cx.notify();
                    } else if v.imports.generation == generation
                        && matches!(v.imports.export, Some(State::Saving(current)) if current == kind)
                    {
                        let same_owner = v.export_current(generation, &profile, &catalog, index, kind);
                        v.imports.export = None;
                        if same_owner {
                            v.imports.notice = "The export review expired. Review it again.".into();
                        } else {
                            v.imports.leave();
                        }
                        cx.notify();
                    }
                });
                return;
            }
            let result = async {
                if !accepted || !restored || !current(&this, cx) { return Err("Imported conversation export cancelled."); }
                let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) = reply else {
                    return Err("Imported conversation export cancelled.");
                };
                if !grant.is_current() || !current(&this, cx) { return Err("Imported conversation export cancelled."); }
                let pending = runtime.consume_imported_transcript(grant.clone()).map_err(|_| "The chosen destination is unavailable.")?;
                // The platform may have started CREATE_NEW already. Revoke the
                // grant on expiry or changed selection before accepting a file;
                // never remove a path or claim the caller's output was deleted.
                let cancelled_destination = "The destination review expired or was cancelled.";
                let file = loop {
                    if !grant.is_current() || !current(&this, cx) {
                        let _ = runtime.set_document_epoch(2);
                        return Err(cancelled_destination);
                    }
                    match pending.poll() {
                        Ok(None) => cx.background_executor().timer(Duration::from_millis(30)).await,
                        Ok(Some(Ok(file))) => break file,
                        _ => return Err("The chosen destination is unavailable. Choose an unused filename."),
                    }
                };
                if !grant.is_current() || !current(&this, cx) {
                    let _ = runtime.set_document_epoch(2);
                    return Err(cancelled_destination);
                }
                let expires = review.expires;
                let bytes = cx.background_executor().spawn(async move {
                    body.write(file, || grant.is_current() && Instant::now() < expires)
                }).await.map_err(|_| "The export write could not be confirmed. Check the chosen destination before trying again.")?;
                Ok(format!("Saved {bytes} bytes of the reviewed imported conversation {}.", kind.label()))
            }.await;
            runtime.revoke();
            while matches!(runtime.poll_closed(), Ok(false)) {
                cx.background_executor().timer(Duration::from_millis(35)).await;
            }
            finish(result.unwrap_or_else(str::to_owned), &this, cx);
        }).detach();
        cx.notify();
    }

    pub(super) fn import_export_panel(&self, mut panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(state) = self.imports.export.as_ref() else { return panel; };
        let generation = self.imports.generation;
        let kind = state.kind();
        let heading_id = if kind != Kind::Markdown { "ordinary.imports.archive.heading" } else { "ordinary.imports.markdown.heading" };
        panel = panel.child(div().id(heading_id).role(Role::Heading)
            .child(format!("Review imported conversation {}", kind.label())));
        let State::Review(review) = state else {
            let status = if matches!(state, State::Preparing(_)) {
                if kind != Kind::Markdown { "Checking the saved messages and archived files…" }
                    else { "Checking the saved conversation text for Markdown export…" }
            } else { self.imports.notice.as_str() };
            return panel.child(div().id("ordinary.imports.archive.status").role(Role::Status)
                .child(status.to_owned()));
        };
        if !self.imports.notice.is_empty() {
            panel = panel.child(div().id("ordinary.imports.archive.review-notice").role(Role::Status)
                .child(self.imports.notice.clone()));
        }
        if let Some(card) = review.catalog.items().get(review.index) {
            panel = panel.child(line("ordinary.imports.archive.title", plain(&card.title, 512)));
        }
        let expired = Instant::now() >= review.expires;
        if expired {
            panel = panel.child(div().id("ordinary.imports.archive.expired").role(Role::Status)
                .child("This review has expired. Discard it and review the export again."));
        }
        let save_digest = review.digest.clone();
        let discard_digest = review.digest.clone();
        let details = match kind {
            Kind::Archive => "This portable ZIP includes the saved native archive details and exact available attachment bytes. Missing source bytes remain unavailable. The archive preserves original source and message positions. Native reimport also assigns local part numbers. The earlier app imports only readable text and omits attachment bytes and annotations. It can reject messages over its 1 MiB text limit. Keep this ZIP for the retained images and metadata.",
            Kind::RetainedFiles => "This ZIP contains retained conversation text and original saved file bytes, including embedded metadata. It omits original provider metadata and unsupported or missing data. Native reimport creates a MuseBench portable copy. Keep the original export for anything not retained.",
            Kind::Markdown => "The Markdown contains unfiltered retained message text and omission notices. Original missing content and attachments are excluded. Check the summary for known omissions and keep the original export for its other data.",
        };
        let (save_id, save_label) = match kind {
            Kind::Archive | Kind::RetainedFiles => ("ordinary.imports.archive.save", "Save reviewed ZIP…"),
            Kind::Markdown => ("ordinary.imports.markdown.save", "Save reviewed Markdown…"),
        };
        let scope = if kind != Kind::Markdown { "archive" } else { "markdown" };
        panel.child(line(format!("ordinary.imports.{scope}.summary"), review.summary.clone()))
            .child(line(format!("ordinary.imports.{scope}.digest"), format!("SHA-256  {}", review.digest)))
            .child(format!("{} bytes · Local, unencrypted {} · Choose a new filename. Existing files cannot be replaced.", review.bytes, kind.label()))
            .child(details)
            .child(if kind != Kind::Markdown {
                "Conversation text and images can contain private information. Review the destination before sharing."
            } else {
                "Unfiltered conversation text can contain private information. Review the destination before sharing."
            })
            .child(Button::new(save_id).label(save_label)
                .on_activate(self.busy() || expired,
                    cx.listener(move |v, _, w, cx| v.save_import_export(generation, kind, &save_digest, w, cx))))
            .child(Button::new("ordinary.imports.archive.discard").label("Discard export review")
                .on_activate(self.busy(), cx.listener(move |v, _, _, cx| {
                    if v.imports.generation == generation && v.imports.export.as_ref().is_some_and(|state| matches!(state,
                        State::Review(review) if review.kind == kind && review.digest == discard_digest)) {
                        v.imports.export = None;
                        v.imports.generation = v.imports.generation.wrapping_add(1);
                        cx.notify();
                    }
                })))
    }
}
