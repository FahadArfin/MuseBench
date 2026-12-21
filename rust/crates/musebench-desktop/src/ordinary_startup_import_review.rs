//! Select a local export, inspect inert messages and explicitly approve a bounded batch.
use super::*;
use crate::platform_runtime::{FileGrantCapability, NativeModalUi, PlatformRuntime, RuntimeReply};
use gpui_kit::component::{input::{Input, InputEvent, InputState}};
use musebench_core::conversation_import::{
    SELECTED_CONVERSATIONS, SELECTED_BYTES, SELECTED_INDEX_TERMS, SELECTED_MESSAGES,
    SELECTED_ATTACHMENT_BYTES, ARCHIVE_MESSAGE_BYTES, ARCHIVE_IMAGE_TOTAL,
};
use musebench_platform::{
    ordinary_profile::ConversationReview,
    services::{FileFilter, FilePurpose, PlatformOutcome, PlatformRequest},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::{collections::BTreeSet, sync::atomic::{AtomicU64, Ordering}};

#[path = "ordinary_import_preview_controls.rs"]
mod controls;
#[path = "ordinary_import_attachments.rs"]
pub(super) mod attachments;
const PAGE: usize = 12;
const TEXT: usize = 4096;
type SearchHit = (usize, Option<(usize, usize)>);
#[derive(Clone, Copy, PartialEq, Eq)]
enum Show { All, New, Duplicates, Selected }

#[derive(Default)]
pub(super) struct ReviewState {
    generation: u64,
    pending: bool,
    review: Option<Preview>,
}
struct Preview {
    source: Arc<ConversationReview>,
    // Keep the picker authority until discard, expiry or the end of commit.
    _runtime: PlatformRuntime,
    grant: FileGrantCapability,
    selection: Option<Selection>,
    chosen: BTreeSet<usize>,
    query: Entity<InputState>,
    _query_events: Subscription,
    applied_query: String,
    format: Option<&'static str>,
    show: Show,
    matches: Vec<SearchHit>,
    snippets: Vec<Option<String>>,
    rows: Vec<SearchHit>,
    start: usize,
    reading: Option<(usize, usize, usize)>,
    viewer: attachments::Viewer,
    searching: bool,
    revision: u64,
    notice: String,
}
impl ReviewState {
    pub(super) fn busy(&self) -> bool { self.pending }
    pub(super) fn open(&self) -> bool { self.review.is_some() || self.pending }
    pub(super) fn leave(&mut self) {
        if self.pending { return; }
        self.generation = self.generation.wrapping_add(1);
        self.review = None;
    }
}
impl Preview {
    fn valid(&self) -> bool { self.grant.is_current() && !self.source.expired() }
    fn pending_search(&self, cx: &App) -> bool {
        self.query.read(cx).value().trim().to_lowercase() != self.applied_query
    }
    fn reset_search(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        if self.query.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) { return false; }
        self.query.update(cx, |i, cx| i.set_value(String::new(), w, cx));
        self.applied_query.clear();
        self.matches = (0..self.source.export().conversations.len()).map(|i| (i, None)).collect();
        self.snippets.clear();
        self.start = 0;
        true
    }
    fn filter(&mut self) {
        self.rows = self.matches.iter().copied().filter(|&(index, _)| {
            let row = &self.source.export().conversations[index];
            self.format.is_none_or(|format| row.format == format) && match self.show {
                Show::All => true,
                Show::New => !self.source.duplicate(index),
                Show::Duplicates => self.source.duplicate(index),
                Show::Selected => self.chosen.contains(&index),
            }
        }).collect();
        self.start = self.start.min(self.rows.len().saturating_sub(1) / PAGE * PAGE);
        self.reading = None;
        self.viewer = attachments::Viewer::default();
    }
    fn counts(&self) -> (usize, usize, usize) {
        let rows = &self.source.export().conversations;
        self.chosen.iter().fold((0, 0, 0), |(messages, bytes, terms), &index| {
            let row = &rows[index];
            (messages + row.messages.len(), bytes + row.text_bytes, terms + row.index_terms)
        })
    }
    fn selected_text_limit(&self) -> usize {
        let extended = self.chosen.len() == 1 && self.chosen.first()
            .and_then(|&index| self.source.export().conversations.get(index))
            .is_some_and(|row| row.messages.len() == 1 && row.messages[0].details.is_some());
        if extended { ARCHIVE_MESSAGE_BYTES } else { SELECTED_BYTES }
    }
    fn limits(&self) -> Result<(), &'static str> {
        let (messages, bytes, terms) = self.counts();
        if self.chosen.len() > SELECTED_CONVERSATIONS { return Err("Choose at most 100 conversations."); }
        if bytes > self.selected_text_limit() {
            return Err("Choose at most 2 MiB of text per import, or select a long portable archive part individually.");
        }
        let (_, inline_bytes, image_bytes) = self.file_counts();
        if inline_bytes > SELECTED_ATTACHMENT_BYTES {
            return Err("Choose at most 2 MiB of inline archived files per import.");
        }
        if image_bytes > ARCHIVE_IMAGE_TOTAL {
            return Err("Choose at most 64 MiB of archived images per import.");
        }
        if messages > SELECTED_MESSAGES { return Err("Choose at most 2,000 messages per import."); }
        if terms > SELECTED_INDEX_TERMS { return Err("Choose fewer conversations to stay within 20,000 search terms."); }
        Ok(())
    }
    fn file_counts(&self) -> (usize, usize, usize) {
        let rows = &self.source.export().conversations;
        self.chosen.iter().fold((0, 0, 0), |(count, bytes, images), &index| {
            let row = &rows[index];
            (count + row.attachment_count, bytes + row.attachment_bytes, images + row.image_bytes)
        })
    }
    fn toggle(&mut self, index: usize) {
        if !self.valid() || index >= self.source.export().conversations.len() || self.source.duplicate(index) { return; }
        self.notice.clear();
        if !self.chosen.remove(&index) {
            self.chosen.insert(index);
            if let Err(reason) = self.limits() {
                self.chosen.remove(&index);
                self.notice = reason.to_owned();
            }
        }
        if self.show == Show::Selected { self.filter(); }
    }
}

impl OrdinaryStartupView {
    pub(super) fn open_conversation_import(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Imports || self.busy() || self.import_review.open()
            || self.closing || !self.allow_native_navigation(w, cx) { return; }
        let hwnd = match HasWindowHandle::window_handle(w).map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => { self.status = "The Windows file chooser is unavailable.".into(); cx.notify(); return; }
        };
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let generation = NEXT.fetch_add(1, Ordering::Relaxed);
        let Ok(mut runtime) = PlatformRuntime::new(hwnd, generation, format!("conversation-review-{generation}")) else {
            self.status = "The Windows file chooser is unavailable.".into(); cx.notify(); return;
        };
        let request = PlatformRequest::PickOpen {
            purpose: FilePurpose::CodeConversation,
            filters: [
                ("All conversation exports", &["json", "zip", "md", "txt"][..]),
                ("ChatGPT, Claude or MuseBench archive", &["zip"][..]),
                ("ChatGPT, Claude or MuseBench JSON", &["json"][..]),
                ("Markdown or plain text", &["md", "txt"][..]),
            ].into_iter().map(|(name, extensions)| FileFilter {
                name: name.into(),
                extensions: extensions.iter().map(|s| (*s).to_owned()).collect(),
            }).collect(),
        };
        let Ok(modal) = NativeModalUi::begin(&mut runtime, request, 1, w, cx, None) else {
            runtime.revoke();
            self.status = "The Windows file chooser could not open.".into(); cx.notify(); return;
        };
        self.import_review.generation = generation;
        self.import_review.pending = true;
        self.status = "Choose an export to review locally.".into();
        let profile = self.saved.profile.clone();
        let selection = self.selected.clone();
        cx.spawn_in(w, async move |this, cx| {
            let current = |this: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                this.update(cx, |v, _| v.section == Section::Imports && !v.closing
                    && v.selected == selection && v.import_review.generation == generation
                    && v.import_review.pending).unwrap_or(false)
            };
            let (valid, result) = loop {
                let valid = current(&this, cx);
                if !valid { let _ = runtime.set_document_epoch(2); }
                match modal.request.reply.poll() {
                    Ok(None) => cx.background_executor().timer(Duration::from_millis(35)).await,
                    reply => break (valid, reply),
                }
            };
            let restored = this.update_in(cx, |_, w, cx| {
                modal.finish(&mut runtime, if valid { 1 } else { 2 }, w, cx)
            }).is_ok_and(|r| r.is_ok_and(|v| v.current));
            let outcome: Result<_, String> = async {
                if !valid || !restored || !current(&this, cx) { return Err("The import selection changed.".into()); }
                let grant = match result {
                    Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant))))
                        if grant.is_current() && grant.purpose() == FilePurpose::CodeConversation => grant,
                    Ok(Some(PlatformOutcome::Cancelled)) => return Ok(None),
                    _ => return Err("Choose a readable local conversation export up to 128 MiB.".into()),
                };
                let pending = runtime.consume_code_conversation(grant.clone())
                    .map_err(|_| "The file selection is no longer available.")?;
                let file = loop {
                    match pending.poll() {
                        Ok(None) => cx.background_executor().timer(Duration::from_millis(25)).await,
                        Ok(Some(Ok(file))) => break file,
                        _ => return Err("The selected export could not be read.".into()),
                    }
                };
                if !grant.is_current() || !current(&this, cx) { return Err("The import selection changed.".into()); }
                let _ = this.update(cx, |v, cx| {
                    v.status = "Reading conversations and identifying duplicates…".into(); cx.notify();
                });
                let review = cx.background_executor().spawn(async move {
                    ConversationReview::prepare(profile, file, Instant::now() + Duration::from_secs(30))
                }).await?;
                if !grant.is_current() || !current(&this, cx) { return Err("The import selection changed.".into()); }
                Ok(Some((Arc::new(review), grant)))
            }.await;
            let _ = this.update_in(cx, |v, w, cx| {
                if v.import_review.generation != generation { return; }
                v.import_review.pending = false;
                match outcome {
                    Ok(Some((source, grant))) if v.section == Section::Imports && !v.closing => {
                        let count = source.export().conversations.len();
                        let query = cx.new(|cx| InputState::new(w, cx)
                            .placeholder("Find text in this export")
                            .validate(|s, _| s.encode_utf16().count() <= 200 && !s.contains('\0')));
                        let query_events = cx.subscribe_in(&query, w, move |view, _, event, w, cx| {
                            if view.import_review.generation != generation || view.section != Section::Imports {
                                return;
                            }
                            match event {
                                InputEvent::PressEnter { secondary: false, shift: false } =>
                                    view.search_conversation_export(w, cx),
                                InputEvent::Change => cx.notify(),
                                _ => {}
                            }
                        });
                        let rows: Vec<SearchHit> = (0..count).map(|i| (i, None)).collect();
                        v.import_review.review = Some(Preview {
                            source, grant, selection, _runtime: runtime, query, chosen: BTreeSet::new(),
                            _query_events: query_events, applied_query: String::new(),
                            format: None, show: Show::All,
                            matches: rows.clone(), snippets: Vec::new(), rows, start: 0, reading: None,
                            viewer: attachments::Viewer::default(),
                            searching: false, revision: 0, notice: String::new(),
                        });
                        v.status = "Review the export before adding anything to your local library.".into();
                        cx.spawn(async move |view, cx| {
                            cx.background_executor().timer(Duration::from_secs(600)).await;
                            let _ = view.update(cx, |v, cx| {
                                if v.import_review.generation == generation && v.import_review.review.is_some()
                                    && !v.import_review.pending {
                                    v.import_review.leave();
                                    v.status = "The preview expired. Choose the file again to continue.".into();
                                    cx.notify();
                                }
                            });
                        }).detach();
                    }
                    Ok(_) => v.status = "Import cancelled.".into(),
                    Err(reason) => v.status = reason,
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn search_conversation_export(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.import_review.pending { return; }
        let generation = self.import_review.generation;
        let Some(p) = self.import_review.review.as_mut() else { return; };
        if p.searching || !p.valid() || p.selection != self.selected || p.reading.is_some()
            || p.query.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) { return; }
        let needle = p.query.read(cx).value().trim().to_lowercase();
        let source = p.source.clone();
        p.searching = true;
        p.revision = p.revision.wrapping_add(1);
        p.notice.clear();
        let task = cx.background_executor().spawn(async move {
            let mut matches = Vec::new();
            let mut snippets = vec![None; source.export().conversations.len()];
            for (i, row) in source.export().conversations.iter().enumerate() {
                if source.expired() { break; }
                if needle.is_empty() { matches.push((i, None)); continue; }
                let hit = row.messages.iter().enumerate().find_map(|(idx, msg)| {
                    let lower = msg.text.to_lowercase();
                    let pos = lower.find(&needle)?;
                    // A lowercase mapping may expand one Unicode scalar into several.
                    let mut bytes = 0;
                    let offset = msg.text.chars().take_while(|c| {
                        bytes += c.to_lowercase().map(char::len_utf8).sum::<usize>();
                        bytes <= pos
                    }).count();
                    let start = offset.saturating_sub(40);
                    let mut snippet = if start > 0 { "…".to_owned() } else { String::new() };
                    let mut chars = msg.text.chars().skip(start);
                    snippet.extend(chars.by_ref().take(240));
                    if chars.next().is_some() { snippet.push('…'); }
                    snippets[i] = Some(snippet);
                    Some((idx, offset / TEXT))
                });
                if hit.is_some() || row.title.to_lowercase().contains(&needle) { matches.push((i, hit)); }
            }
            (needle, matches, snippets)
        });
        cx.spawn(async move |this, cx| {
            let (needle, hits, snippets) = task.await;
            let _ = this.update(cx, |v, cx| {
                if generation != v.import_review.generation { return; }
                if let Some(p) = v.import_review.review.as_mut() {
                    p.searching = false;
                    if v.section != Section::Imports || v.closing || !p.valid() || p.selection != v.selected {
                        p.notice = "The preview expired or the selection changed. Choose the export again.".into();
                        cx.notify();
                        return;
                    }
                    p.revision = p.revision.wrapping_add(1);
                    p.applied_query = needle;
                    p.matches = hits;
                    p.snippets = snippets;
                    p.start = 0;
                    p.filter();
                    cx.notify();
                }
            });
        }).detach();
        cx.notify();
    }

    fn confirm_conversation_export(&mut self, cx: &mut Context<Self>) {
        if self.section != Section::Imports || self.busy() || self.closing { return; }
        let Some(p) = self.import_review.review.as_ref() else { return; };
        if !p.valid() || p.searching || p.pending_search(cx) || p.chosen.is_empty()
            || p.limits().is_err() || p.selection != self.selected {
            self.status = "The selection changed or expired. Choose the export again.".into();
            cx.notify();
            return;
        }
        let source = p.source.clone();
        let grant = p.grant.clone();
        let selected = p.chosen.iter().copied().collect::<Vec<_>>();
        let generation = self.import_review.generation;
        self.import_review.pending = true;
        self.status = "Verifying the export and adding selected conversations…".into();
        let job = cx.background_executor().spawn(async move {
            source.confirm_current(&selected, Instant::now() + Duration::from_secs(30), || grant.is_current())
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |v, cx| {
                if v.import_review.generation != generation { return; }
                v.import_review.pending = false;
                v.imports.leave();
                let retain = v.section == Section::Imports && !v.closing
                    && v.import_review.review.as_ref().is_some_and(|p| p.valid() && p.selection == v.selected);
                match result {
                    Ok((imported, skipped)) => {
                        v.status = format!("Imported {imported} conversations. Skipped {skipped} duplicates.");
                        if let Some(p) = v.import_review.review.as_mut().filter(|_| retain) {
                            // Reuse the original held file only within its original lifetime.
                            // Every subsequent batch still needs a new explicit confirmation.
                            p.revision = p.revision.wrapping_add(1);
                            p.chosen.clear();
                            if p.show == Show::Selected { p.show = Show::New; }
                            p.filter();
                            p.notice = v.status.clone();
                        } else {
                            v.import_review.leave();
                        }
                    }
                    Err(reason) => {
                        v.import_review.leave();
                        v.status = reason;
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
