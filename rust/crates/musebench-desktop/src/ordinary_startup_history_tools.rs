use super::*;
use crate::platform_runtime::{NativeModalUi, PlatformRuntime, RuntimeReply};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use musebench_core::ordinary_code_protocol::{
    OrdinaryCodeHistoryFindParams as Find, OrdinaryCodeHistoryFindParamsCursor as Cursor,
    OrdinaryCodeHistoryFindParamsDirection as Direction,
};
use musebench_platform::{
    ordinary_profile::{OrdinarySavedTranscript as Transcript, SavedTranscriptSource as Source},
    services::{FileFilter, FilePurpose, PlatformOutcome, PlatformRequest},
};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::atomic::{AtomicU64, Ordering};

// Search runs on the background executor. Bound time spent waiting for the
// session lock by the same deadline as the retained-history request.
fn history_lock_until<T>(mutex: &std::sync::Mutex<T>, deadline: Instant) -> Option<std::sync::MutexGuard<'_, T>> {
    loop {
        let remaining = deadline.checked_duration_since(Instant::now())?;
        if remaining.is_zero() { return None; }
        match mutex.try_lock() {
            Ok(guard) => return Some(guard),
            Err(std::sync::TryLockError::Poisoned(_)) => return None,
            Err(std::sync::TryLockError::WouldBlock) => {
                std::thread::sleep(remaining.min(Duration::from_millis(10)));
            }
        }
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn saved_history_lock_respects_deadline_and_poisoning() {
    let lock = std::sync::Mutex::new(7);
    assert_eq!(*history_lock_until(&lock, Instant::now() + Duration::from_secs(1)).unwrap(), 7);
    let held = lock.lock().unwrap();
    assert!(history_lock_until(&lock, Instant::now()).is_none());
    // A contended lock must also expire after a future deadline, without
    // acquiring the guard or treating the search as an empty result.
    let deadline = Instant::now() + Duration::from_millis(20);
    assert!(history_lock_until(&lock, deadline).is_none());
    assert!(Instant::now() >= deadline);
    drop(held);
    let poisoned = std::sync::Mutex::new(());
    std::thread::scope(|scope| {
        let join = scope.spawn(|| { let _guard = poisoned.lock().unwrap(); panic!("fixture poison"); });
        assert!(join.join().is_err());
    });
    assert!(history_lock_until(&poisoned, Instant::now() + Duration::from_secs(1)).is_none());
}
#[derive(Clone, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
struct Hit {
    message_id: String,
    role: String,
    offset: u64,
    length: u64,
    excerpt: String,
    excerpt_offset: u64,
    excerpt_units: Vec<u16>,
    capture_truncated: bool,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct Found {
    hit: Option<Hit>,
    message_revision: Option<String>,
    coverage: String,
    wrapped: bool,
}
impl Found {
    pub(super) fn reviewed(&self, owner: Selection, generation: Option<String>, query: String) -> Option<ReviewedHit> {
        let hit = self.hit.as_ref()?;
        Some(ReviewedHit {
            owner,
            generation,
            query,
            id: hit.message_id.clone(),
            role: hit.role.clone(),
            position: hit.position(self.message_revision.as_deref()?)?,
        })
    }
}
#[derive(Clone, PartialEq)]
pub(super) struct ReviewedHit {
    owner: Selection,
    generation: Option<String>,
    query: String,
    pub(super) id: String,
    pub(super) role: String,
    pub(super) position: history_viewport::ReadingPosition,
}

impl Hit {
    fn highlighted_excerpt(&self) -> gpui_kit::StyledText {
        // The source can clip an outer surrogate at either excerpt boundary.
        // Translate offsets using the same lossy conversion as the displayed string.
        let plain = gpui_kit::StyledText::new(self.excerpt.clone());
        let Some((left, matched)) = self.offset.checked_sub(self.excerpt_offset)
            .and_then(|offset| usize::try_from(offset).ok()).and_then(|start| {
                let end = start.checked_add(usize::try_from(self.length).ok()?)?;
                Some((self.excerpt_units.get(..start)?, self.excerpt_units.get(start..end)?))
            }) else { return plain };
        let Ok(text) = String::from_utf16(matched) else { return plain };
        let begin = String::from_utf16_lossy(left).len();
        let range = begin..begin + text.len();
        if text.is_empty() || self.excerpt.get(range.clone()) != Some(text.as_str()) { return plain; }
        plain.with_highlights([(range, gpui_kit::HighlightStyle {
            color: Some(rgb(0x201500).into()),
            background_color: Some(rgb(0xffdb73).into()),
            ..Default::default()
        })])
    }

    fn position(&self, revision: &str) -> Option<history_viewport::ReadingPosition> {
        use saved_history::BODY_UNITS;
        let start = usize::try_from(self.offset.checked_sub(self.excerpt_offset)?).ok()?;
        let length = usize::try_from(self.length).ok()?;
        let units = self.excerpt_units.get(start..start.checked_add(length)?)?;
        if units.is_empty() || revision.is_empty() {
            return None;
        }
        // The saved reader moves a scalar split at the end of a chunk to
        // the next displayed part. Keep the complete matched text visible
        // even if the rest of the phrase straddles two parts.
        let first = usize::try_from(self.offset).ok()?;
        let text = String::from_utf16(units).ok()?;
        let last_of_first = first.checked_add(text.chars().next()?.len_utf16() - 1)?;
        Some(history_viewport::ReadingPosition {
            message_id: self.message_id.clone(),
            revision: revision.into(),
            body_offset: last_of_first / BODY_UNITS * BODY_UNITS,
            matched: Some((first, text)),
        })
    }
}
#[path="ordinary_startup_message_sources.rs"]
mod sources;
#[path="ordinary_startup_chat_export.rs"]
mod archive;
#[path="ordinary_startup_chat_clipboard.rs"]
mod clipboard;
#[path="ordinary_history_find_keys.rs"]
mod find_keys;
#[path="ordinary_startup_history_loaded.rs"]
mod loaded;
#[path = "ordinary_startup_prompt_recall.rs"]
mod recall;
pub(super) struct HistoryTools {
    recall: Option<recall::Recall>,
    field_owner: Option<Selection>,
    pending_scan: Option<gpui_kit::Task<()>>,
    restore_focus: Option<WeakFocusHandle>,
    loaded_scope: bool,
    loaded: Option<loaded::Loaded>,
    loaded_scan_serial: u64,
    loaded_scanning: bool,
    archive: Option<archive::Review>,
    dataset_exporting: bool,
    share: Option<clipboard::Share>,
    share_exporting: bool,
    sources:sources::Sources,
    visible: bool,
    input: Entity<InputState>,
    _change: Subscription,
    found: Option<Found>,
    query: String,
    owner: Option<Selection>,
    generation: Option<String>,
    notice: String,
    pub(super) research_open: Option<(Option<Selection>, String, String)>,
    pub exporting: bool,
}
impl HistoryTools {
    pub(super) fn share_private(&self) -> bool { self.share.is_some() || self.share_exporting }
    pub(super) fn dataset_private(&self) -> bool {
        self.dataset_exporting || self.archive.as_ref().is_some_and(|review|review.scope==Source::Dataset)
    }
    pub(super) fn recall_active(&self)->bool{self.recall.is_some()}

    pub(super) fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Find text in this chat")
                .validate(|s, _| s.encode_utf16().count() <= 500)
        });
        let change = cx.subscribe_in(&input, w, |this, _, e, window, cx| {
            if matches!(e, InputEvent::Change) {
                this.reset_loaded_match();
                this.history_tools.found = None;
                this.history_tools.notice.clear();
                this.schedule_loaded_find(window, cx);
                cx.notify();
            } else if let InputEvent::PressEnter { secondary: false, shift } = e {
                if this.section == Section::Code && this.history_tools.visible
                    && !this.history_tools.share_private() && !this.closing {
                    this.find_saved_message(!*shift, window, cx);
                }
            }
        });
        Self {
            recall: None,
            field_owner: None,
            pending_scan: None,
            restore_focus: None,
            loaded_scope: false,
            loaded: None,
            loaded_scan_serial: 0,
            loaded_scanning: false,
            sources:Default::default(),
            archive:None,
            dataset_exporting:false,
            share:None,
            share_exporting:false,
            visible: false,
            input,
            _change: change,
            found: None,
            query: String::new(),
            owner: None,
            generation: None,
            notice: String::new(),
            research_open: None,
            exporting: false,
        }
    }
}
impl OrdinaryStartupView {
    pub(super) fn reviewed_history_hit(&self, cx: &App) -> Option<ReviewedHit> {
        let tools = &self.history_tools;
        let found = tools.found.as_ref()?;
        let owner = self.history_owner()?;
        let generation = self.local_cli.history_peer().map(|(peer, _)| peer.opened().command_id.clone());
        if tools.owner.as_ref() != Some(&owner)
            || tools.generation != generation
            || tools.input.read(cx).value().as_ref() != tools.query
        {
            return None;
        }
        found.reviewed(owner, generation, tools.query.clone())
    }

    fn history_owner(&self) -> Option<Selection> {
        self.selected
            .clone()
            .filter(|s| Some(s) == self.saved.sidebar.active.as_ref() && s.task_id.is_some())
    }
    pub(super) fn reconcile_chat_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.history_tools.share_private() && self.share_revision().is_none() {
            self.history_tools.share = None;
        }
        let owner = self.history_owner();
        if self.history_tools.archive.as_ref().is_some_and(|review|
            review.scope==Source::Dataset && (!self.dataset_review_route()
                || !owner.as_ref().is_some_and(|owner|review.current(owner,&self.saved.profile)))) {
            self.history_tools.archive=None;
        }
        if self.history_tools.recall.is_some() && !self.recall_current() {
            self.history_tools.recall = None;
        }
        if self.history_tools.field_owner == owner {
            let generation = self.local_cli.history_peer().map(|(p, _)| p.opened().command_id.clone());
            if self.history_tools.owner.is_some() && self.history_tools.generation != generation {
                self.reset_loaded_match();
                self.history_tools.pending_scan = None;
                self.history_tools.found = None;
                self.history_tools.owner = None;
                self.history_tools.notice.clear();
            }
            return;
        }
        self.reset_loaded_match();
        let tools = &mut self.history_tools;
        tools.field_owner = owner;
        tools.pending_scan = None;
        tools.visible = false;
        tools.restore_focus = None;
        tools.query.clear();
        tools.found = None;
        tools.owner = None;
        tools.notice.clear();
        if !tools.input.read(cx).value().is_empty() {
            tools.input.update(cx, |field,cx| field.set_value("", w, cx));
        }
    }

    fn schedule_loaded_find(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.history_tools.pending_scan = None;
        if !self.history_tools.visible || !self.history_tools.loaded_scope || !self.chat_find_open() || self.history_tools.share_private() { return; }
        let query = self.history_tools.input.read(cx).value().to_string();
        if query.is_empty() { return; }
        let owner = self.history_owner();
        let generation = self.local_cli.history_peer().map(|(p,_)| p.opened().command_id.clone());
        let position = find_keys::reading_state(&self.history_viewport.state);
        self.history_tools.pending_scan = Some(cx.spawn_in(w, async move |view,cx| {
            cx.background_executor().timer(Duration::from_millis(180)).await;
            let _ = view.update_in(cx, |this,w,cx| {
                if this.section == Section::Code && this.chat_find_focused(w,cx)
                    && this.history_tools.loaded_scope && this.history_tools.loaded.is_none()
                    && this.history_owner() == owner && !this.session_browser_open()
                    && this.local_cli.history_peer().map(|(p,_)| p.opened().command_id.clone()) == generation
                    && find_keys::reading_state(&this.history_viewport.state) == position
                    && this.history_tools.input.read(cx).value().as_ref() == query {
                    this.find_saved_message(true,w,cx);
                }
            });
        }));
    }

    fn switch_chat_find_scope(&mut self, loaded: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Code || self.closing || !w.is_visible() || !w.is_window_active()
            || !self.history_tools.visible || self.history_tools.share_private() || self.history_tools.dataset_private()
            || self.history_tools.archive.is_some() || self.history_tools.recall.is_some() || self.session_browser_open()
            || self.history_owner().is_none() || self.history_tools.field_owner != self.history_owner()
            || self.busy_with_cli(self.local_cli.transitioning()) || native_composition()
            || self.history_tools.input.update(cx, |i,cx| i.marked_text_range(w,cx).is_some()) { return; }
        if self.history_tools.loaded_scope == loaded { return; }
        self.reset_loaded_match();
        self.history_tools.loaded_scope = loaded;
        self.history_tools.found = None;
        self.history_tools.notice.clear();
        self.history_tools.input.update(cx, |field,cx| field.focus(w,cx));
        self.schedule_loaded_find(w,cx);
        cx.notify();
    }

    fn find_saved_message(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.history_owner() else {
            return;
        };
        if !self.history_tools.visible || self.history_tools.field_owner.as_ref() != Some(&owner)
            || self.section != Section::Code || self.closing || self.history_tools.share_private()
            || self.history_tools.recall.is_some() || self.session_browser_open()
            || native_composition() || self.busy_with_cli(self.local_cli.transitioning())
            || self
                .history_tools
                .input
                .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
        {
            return;
        }
        let query = self.history_tools.input.read(cx).value().to_string();
        if query.is_empty() {
            return;
        }
        if self.history_tools.loaded_scope {
            self.find_loaded_message(forward, owner, query, w, cx);
            return;
        }
        let connected = self.local_cli.history_peer();
        let generation = connected.as_ref().map(|(peer,_)|peer.opened().command_id.clone());
        let cursor = if self.history_tools.owner.as_ref() == Some(&owner)
            && self.history_tools.generation == generation
            && self.history_tools.query == query
        {
            self.history_tools.found.as_ref().and_then(|f|f.hit.as_ref()).map(|h| Cursor {
                message_id: h.message_id.clone(),
                offset: h.offset,
            })
        } else {
            None
        };
        let params = Find {
            project_id: owner.project_id.clone(),
            task_id: owner.task_id.clone().unwrap(),
            query: query.clone(),
            cursor,
            direction: if forward {
                Direction::V0
            } else {
                Direction::V1
            },
        };
        self.history_tools.owner = Some(owner.clone());
        self.history_tools.generation = generation.clone();
        self.history_tools.query = query.clone();
        self.history_tools.found = None;
        self.history_tools.notice = "Searching saved messages…".into();
        self.loading = true;
        let profile = self.saved.profile.clone();
        let op = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(6);
            let result = if let Some((peer, saved)) = connected {
                let saved = history_lock_until(&saved, deadline)?;
                saved.retained_history(&peer, deadline).ok()?.find_chat_history(&params, deadline).ok()?
            } else {
                Transcript::find(profile, &params, deadline).ok()?
            };
            serde_json::from_value::<Found>(result).ok()
        });
        cx.spawn_in(w,async move |this,cx|{
            let found=op.await;
            let _=this.update(cx,|this,cx|{
                this.loading=false;
                let current_generation=this.local_cli.history_peer().map(|(peer,_)|peer.opened().command_id.clone());
                if !this.history_tools.loaded_scope && current_generation==generation && this.history_owner().as_ref()==Some(&owner)&&this.history_tools.input.read(cx).value().as_ref()==query {
                    match found {
                        Some(result)=>{this.history_tools.notice=match &result.hit{
                            Some(hit)=>format!("{} · {} · UTF-16 offset {}, length {}{}{}",result.coverage,hit.role,hit.offset,hit.length,if result.wrapped{" · wrapped"}else{""},if hit.capture_truncated{" · retained body truncated"}else{""}),
                            None=>format!("No match in the searchable retained text for {} history. Earlier captures may be incomplete.",result.coverage),
                        };this.history_tools.found=Some(result);}
                        None=>this.history_tools.notice="Search could not be completed: the chat may have changed, or retained history may exceed a read or time limit. This is not a no-match result. Reopen the chat or try a narrower scope; continuation after an incomplete scan is unavailable.".into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn settings_data_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        if self.history_tools.dataset_private() { return self.chat_archive_controls(busy,cx); }
        let sidebar = &self.saved.sidebar;
        let active = self.selected.as_ref().filter(|owner| Some(*owner) == sidebar.active.as_ref());
        let chat = active.and_then(|owner| sidebar.known_tasks().find(|row|
            row.project_id == owner.project_id && Some(row.id.as_str()) == owner.task_id.as_deref()));
        let folder = active.and(sidebar.active_project_root.as_deref()).unwrap_or("No project selected");
        div().flex().flex_col().gap_2()
            .child(format!("Local projects · {}", sidebar.project_page.as_ref().map_or(sidebar.projects.len(),|p|p.total)))
            .child(format!("Current project folder · {folder}"))
            .child(chat.map_or("Open a Muse Code chat to export its messages.", |row| row.title.as_str()).to_owned())
            .child(Button::new("ordinary.settings.data.export").label("Export Markdown")
                .on_activate(busy || self.history_tools.exporting || chat.is_none(), cx.listener(|this, _, w, cx|
                    this.export_saved_chat(Source::VisibleChat, w, cx))))
            .child(self.chat_archive_controls(busy || chat.is_none(), cx))
            .child("Export appearance, typing, file preview and run notification preferences for another local workspace.")
            .child(Button::new("ordinary.settings.data.preferences").label("Export preferences")
                .on_activate(busy || self.appearance.review.is_none(), cx.listener(|this, _, w, cx|
                    this.export_settings_preferences(false, w, cx))))
            .child("Optional: include the reviewed default new-chat reasoning level. Approval and provider suggestion settings are excluded.")
            .children(self.appearance.review.as_ref().map(|review| format!("Reviewed default new-chat reasoning: {}.", review.value.chat_defaults.reasoning)))
            .child(Button::new("ordinary.settings.data.preferences.reasoning").label("Export preferences including new-chat reasoning")
                .on_activate(busy || self.appearance.review.is_none(), cx.listener(|this, _, w, cx|
                    this.export_settings_preferences(true, w, cx))))
    }
    pub(super) fn export_saved_chat(&mut self, scope: Source, w: &mut Window, cx: &mut Context<Self>) {
        let Some(owner) = self.history_owner() else {
            return;
        };
        if self.busy() || self.history_tools.exporting || self.history_tools.dataset_private() && scope!=Source::Dataset
            || scope==Source::Dataset && (!w.is_visible() || !w.is_window_active())
            || !self.allow_native_navigation(w, cx) {
            return;
        }
        let hwnd = match w.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get() as usize,
            _ => return,
        };
        let archive = scope == Source::PortableArchive;
        let dataset = scope == Source::Dataset;
        let share = if scope == Source::ChatClipboard {
            let Some(review) = self.share_save_review() else { return };
            Some(review)
        } else { None };
        let filtered=share.is_some_and(|review|review.hidden.is_some());
        let (mut reviewed,check) = if archive || dataset {
            let Some(review) = self.history_tools.archive.as_ref().filter(|r| r.scope == scope
                && r.current(&owner,&self.saved.profile) && (!dataset || self.dataset_review_route())) else {
                self.status = "Review the export again before saving.".into();
                cx.notify();
                return;
            };
            let Some(check)=review.write_check() else {
                self.status="Review the final selected pairs before saving.".into();
                cx.notify();
                return;
            };
            (self.history_tools.archive.take(),Some(check))
        } else { (None,None) };
        self.history_tools.exporting = true;
        self.history_tools.dataset_exporting = dataset;
        self.history_tools.share_exporting = filtered;
        if filtered { self.app_control.suspend_document_frame(); }
        self.status = if filtered {"Checking the exact filtered Markdown…"}else{"Preparing the selected chat export…"}.into();
        let p = self.saved.profile.clone();
        let who = owner.clone();
        let op = cx.background_executor().spawn(async move {
            let body = Transcript::capture(
                p,
                &who.project_id,
                who.task_id.as_deref().unwrap(),
                scope,
                Instant::now() + Duration::from_secs(if archive || dataset { 30 } else { 8 }),
            )?;
            if let Some(expected) = share {
                if body.clipboard_revision()? != expected.revision {
                    return Err(musebench_platform::ordinary_profile::ColdComposerError::Stale);
                }
                if let Some(hidden)=expected.hidden {
                    body.verify_reviewed_filtered_markdown(expected.revision,expected.digest,expected.bytes,hidden)?;
                }
            }
            if let Some(check)=check { check.prepare(body) } else { Ok(body) }
        });
        cx.spawn_in(w, async move |this, cx| {
            let close = |s: &str, this: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                let _ = this.update(cx, |v, cx| {
                    v.history_tools.exporting = false;
                    v.history_tools.dataset_exporting = false;
                    v.history_tools.share_exporting = false;
                    v.status = s.into();
                    cx.notify();
                });
            };
            let Ok(body) = op.await else {
                close(if reviewed.is_some() { "The saved chat, files or review changed. Review the export again." }
                    else if share.is_some() { "The transcript could not be verified. Review the chat again before saving." }
                    else { "This chat could not be captured for export." }, &this, cx);
                return;
            };
            let current = |this: &WeakEntity<Self>, cx: &mut AsyncWindowContext| {
                this.update_in(cx, |v,w,_| {
                    !v.closing && !v.opening && v.history_owner().as_ref() == Some(&owner)
                        && v.history_tools.exporting && reviewed.as_ref().is_none_or(|r| r.current(&owner,&v.saved.profile))
                        && (!dataset || v.dataset_review_route())
                        && share.is_none_or(|expected| w.is_visible() && v.share_save_review()==Some(expected))
                })
                .unwrap_or(false)
            };
            if !current(&this, cx) {
                close("The selected chat changed.", &this, cx);
                return;
            }
            static NEXT: AtomicU64 = AtomicU64::new(1);
            let serial = NEXT.fetch_add(1, Ordering::Relaxed);
            let Ok(mut runtime) =
                PlatformRuntime::new(hwnd, serial, format!("saved-chat-export-{serial}"))
            else {
                close("The save dialog is unavailable.", &this, cx);
                return;
            };
            let request = PlatformRequest::PickSave {
                purpose: if filtered {FilePurpose::CodeFilteredTranscript}else{FilePurpose::CodeTranscript},
                suggested_name: if filtered {
                    "MuseBench-chat-filtered.md"
                } else if dataset {
                    "MuseBench-chat.jsonl"
                } else if archive {
                    "MuseBench-conversation.zip"
                } else if scope == Source::RetainedHistory {
                    "MuseBench-history.md"
                } else {
                    "MuseBench-chat.md"
                }
                .into(),
                filters: vec![FileFilter {
                    name: if dataset { "Chat dataset (JSONL)" } else if archive { "MuseBench conversation ZIP" } else { "Markdown" }.into(),
                    extensions: vec![if dataset { "jsonl" } else if archive { "zip" } else { "md" }.into()],
                }],
            };
            let opened = this.update_in(cx, |v, w, cx| {
                v.status = if filtered { "Choose a new .md file for the exact reviewed filtered transcript." }
                    else if dataset { "Choose a .jsonl destination for the reviewed pairs." }
                    else if archive { "Choose a .zip destination for the reviewed conversation." }
                    else { "Choose where to save the Markdown file." }.into();
                cx.notify();
                NativeModalUi::begin(&mut runtime, request, 1, w, cx, None)
            });
            let Ok(Ok(modal)) = opened else {
                runtime.revoke();
                close("The save dialog could not open.", &this, cx);
                return;
            };
            let (accepted, reply) = loop {
                let valid = current(&this, cx);
                if !valid {
                    runtime.set_document_epoch(2).ok();
                }
                match modal.request.reply.poll() {
                    Ok(None) => {
                        cx.background_executor()
                            .timer(Duration::from_millis(40))
                            .await
                    }
                    r => break (valid, r),
                }
            };
            let restored = this
                .update_in(cx, |_, w, cx| {
                    modal.finish(&mut runtime, if accepted { 1 } else { 2 }, w, cx)
                })
                .is_ok_and(|r| r.is_ok_and(|m| m.current));
            let restore_cancelled_review = dataset && accepted && restored && current(&this,cx)
                && matches!(&reply,Ok(Some(PlatformOutcome::Cancelled)));
            let done = async {
                if !accepted || !restored || !current(&this, cx) {
                    return Err("Chat export cancelled.");
                }
                let Ok(Some(PlatformOutcome::Completed(RuntimeReply::FileGrant(grant)))) = reply
                else {
                    return Err("Chat export cancelled.");
                };
                let pending = if filtered {runtime.consume_code_filtered_transcript(grant.clone())}
                    else {runtime.consume_code_transcript(grant.clone())}
                    .map_err(|_| "The chosen destination is unavailable.")?;
                let mut valid=true;
                let mut file = loop {
                    if filtered && valid && !current(&this,cx){
                        valid=false;
                        let _=runtime.set_document_epoch(2);
                    }
                    match pending.poll() {
                        Ok(None) => {
                            cx.background_executor()
                                .timer(Duration::from_millis(30))
                                .await
                        }
                        Ok(Some(Ok(file))) if valid => break file,
                        _ => return Err("The chosen destination is unavailable."),
                    }
                };
                if !current(&this, cx) || !grant.is_current() {
                    return Err("The selected chat or save destination changed.");
                }
                let coverage = body
                    .coverage
                    .clone()
                    .unwrap_or_else(|| "visible chat".into());
                let truncated = body.truncated;
                let bytes = if let Some(expected)=share.filter(|review|review.hidden.is_some()) {
                    let live=Arc::new(std::sync::atomic::AtomicBool::new(true));
                    let worker_live=live.clone();
                    let hidden=expected.hidden.unwrap_or_default();
                    let job=cx.background_executor().spawn(async move{
                        body.write_reviewed_filtered_markdown(expected.revision,expected.digest,expected.bytes,
                            hidden,&mut file,||worker_live.load(Ordering::Acquire) && grant.is_current())
                    });
                    let mut job=std::pin::pin!(job);
                    loop {
                        if !current(&this,cx){live.store(false,Ordering::Release);}
                        use std::{future::Future,task::Poll};
                        let mut timer=std::pin::pin!(cx.background_executor().timer(Duration::from_millis(30)));
                        if let Some(result)=std::future::poll_fn(|context|{
                            if let Poll::Ready(result)=job.as_mut().poll(context){return Poll::Ready(Some(result));}
                            if timer.as_mut().poll(context).is_ready(){return Poll::Ready(None);}
                            Poll::Pending
                        }).await {break result;}
                    }
                } else {
                    cx.background_executor().spawn(async move{
                        if let Some(expected)=share {
                            body.write_reviewed_markdown(expected.revision,&mut file,||grant.is_current())
                        }else{
                            body.write(&mut file,||grant.is_current())
                        }
                    }).await
                }.map_err(|_|"The file write could not be confirmed. Check the chosen destination.")?;
                Ok(format!(
                    "Saved {bytes} bytes of {coverage} as {}.{}",
                    if filtered { "filtered Markdown" } else if dataset { "a JSONL dataset" } else if archive { "a conversation ZIP" } else { "Markdown" },
                    if truncated > 0 {
                        format!(" {truncated} retained messages had truncated captures.")
                    } else {
                        String::new()
                    }
                ))
            }
            .await;
            runtime.revoke();
            while matches!(runtime.poll_closed(), Ok(false)) {
                cx.background_executor()
                    .timer(Duration::from_millis(35))
                    .await;
            }
            if restore_cancelled_review {
                if let Some(mut review)=reviewed.take() {
                    let restored=this.update(cx,|v,cx|{
                        if !v.history_tools.exporting || v.history_tools.archive.is_some()
                            || !v.dataset_review_route()
                            || !v.history_owner().as_ref().is_some_and(|owner|review.current(owner,&v.saved.profile)) {
                            return false;
                        }
                        review.invalidate_callbacks();
                        v.app_control.suspend_document_frame();
                        v.history_tools.archive=Some(review);
                        v.history_tools.exporting=false;
                        v.history_tools.dataset_exporting=false;
                        v.status="Save cancelled. Your reviewed pair selection is retained.".into();
                        cx.notify();
                        true
                    }).unwrap_or(false);
                    if restored { return; }
                }
            }
            match done {
                Ok(s) => close(&s, &this, cx),
                Err(s) => close(s, &this, cx),
            }
        })
        .detach();
        cx.notify();
    }
    #[cfg(feature = "standalone")]
    pub(super) fn current_chat_query(&self, expected: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        self.history_tools.visible && self.chat_find_open() && self.history_tools.input.read(cx).value().as_ref() == expected
            && !self.history_tools.input.update(cx, |i,cx| i.marked_text_range(w,cx).is_some())
    }

    pub(super) fn chat_find_open(&self) -> bool {
        (self.history_tools.visible || self.history_tools.recall.is_some()) && self.history_owner().is_some()
    }

    pub(super) fn show_chat_find(&mut self, open: bool, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if open && self.history_tools.recall.as_ref().is_some_and(|r| r.composing(w,cx)) { return false; }
        if !open && self.history_tools.recall.is_some() {
            return self.close_recall(w, cx);
        }
        if self.section != Section::Code || self.history_owner().is_none()
            || self.busy_with_cli(self.local_cli.transitioning())
            || self.history_tools.input.update(cx, |i,cx| i.marked_text_range(w,cx).is_some())
        { return false; }
        self.history_tools.share = None;
        self.history_tools.recall = None;
        if open {
            if !self.history_tools.visible {
                self.history_tools.restore_focus = w.focused(cx).as_ref().map(FocusHandle::downgrade);
            }
            self.history_tools.visible = true;
            self.history_tools.input.update(cx, |field,cx| field.focus(w,cx));
        } else {
            self.reset_loaded_match();
            if self.history_tools.archive.as_ref().is_some_and(|review|review.scope==Source::Dataset) {
                self.history_tools.archive=None;
            }
            self.history_tools.visible = false;
            self.history_tools.pending_scan = None;
            let previous = self.history_tools.restore_focus.take().as_ref().and_then(WeakFocusHandle::upgrade);
            previous.as_ref().unwrap_or(&self.keyboard.history).focus(w,cx);
        }
        cx.notify();
        true
    }

    pub(super) fn chat_find_focused(&self, w: &Window, cx: &App) -> bool {
        self.chat_find_open() && (self.history_tools.recall.is_some() || self.history_tools.share_private() || self.history_tools.dataset_private()
            || self.history_tools.input.read(cx).focus_handle(cx).is_focused(w))
    }

    pub(super) fn saved_history_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let find_busy = self.busy_with_cli(self.local_cli.transitioning());
        let mut panel = div().flex().flex_col().gap_2();
        if self.history_owner().is_none() {
            return panel;
        }
        if let Some(recall) = &self.history_tools.recall {
            return self.recall_panel(recall, cx);
        }
        if self.history_tools.visible && self.history_tools.dataset_private(){
            return panel.child(self.chat_archive_controls(busy,cx));
        }
        panel = panel.child(
            Button::new("ordinary.recall.open")
                .label(if cfg!(feature = "standalone") { "Recall prompt · Ctrl+R" } else { "Recall prompt" })
                .on_activate(self.history_tools.share_private(), cx.listener(|this, _, w, cx| {
                    this.show_prompt_recall(w, cx);
                })),
        ).child(
            Button::new("ordinary.saved.chat-history")
                .label(if self.history_tools.visible {
                    "Hide chat history tools"
                } else {
                    "Find, copy or export messages"
                })
                .on_activate(
                    find_busy,
                    cx.listener(|this, _, w, cx| {
                        this.show_chat_find(!this.history_tools.visible, w, cx);
                    }),
                ),
        );
        if !self.history_tools.share_private(){panel=panel.children(self.reply_comparison_panel(cx));}
        if !self.history_tools.visible {
            return panel;
        }
        if let Some(review) = self.share_controls(busy, cx) {
            return panel.child(review);
        }
        panel = panel.child(self.chat_find_field(cx));
        let mut scopes = div().flex().flex_wrap().gap_2();
        for (id, label, loaded) in [
            ("ordinary.history.scope.loaded", "Loaded messages", true),
            ("ordinary.history.scope.saved", "Saved history", false),
        ] {
            scopes = scopes.child(Button::new(id).label(label).on_activate(
                find_busy || self.history_tools.loaded_scope == loaded,
                cx.listener(move |this, _, w, cx| {
                    this.switch_chat_find_scope(loaded, w, cx);
                }),
            ));
        }
        #[cfg(feature = "standalone")]
        {
            let query = self.history_tools.input.read(cx).value();
            if !query.trim().is_empty() {
                scopes = scopes.children(self.session_browser_entry(Some(query.to_string()), cx));
            }
        }
        panel = panel.child(scopes).child("Enter or F3 for next match · Add Shift for previous · Ctrl+Shift+L switches loaded and saved search");
        if !self.history_tools.loaded_scope {
            panel = panel.child("Ctrl+Enter opens the current saved match");
            if self.history_tools.owner.as_ref() == self.selected.as_ref() && !self.history_tools.notice.is_empty() {
                let notice = self.history_tools.notice.clone();
                panel = panel.child(div().id("ordinary.history.saved.status")
                    .role(Role::Status).aria_label(notice.clone()).child(notice));
            }
        }
        if self.history_tools.loaded_scope {
            let status = self.loaded_status();
            panel = panel.child(div().id("ordinary.history.loaded.status").role(Role::Status)
                .aria_label(status.clone()).child(status));
        }
        let empty = self.history_tools.input.read(cx).value().is_empty();
        panel = panel
            .child(
                div()
                    .flex()
                    .gap_2()
                    .flex_wrap()
                    .child(
                        Button::new("ordinary.saved.history-next")
                            .label("Next match")
                            .on_activate(
                                find_busy || empty,
                                cx.listener(|this, _, w, cx| this.find_saved_message(true, w, cx)),
                            ),
                    )
                    .child(
                        Button::new("ordinary.saved.history-prev")
                            .label("Previous match")
                            .on_activate(
                                find_busy || empty,
                                cx.listener(|this, _, w, cx| this.find_saved_message(false, w, cx)),
                            ),
                    )
                    .child(self.clipboard_controls(busy, cx))
                    .child(
                        Button::new("ordinary.transcript.export")
                            .label("Export current Code chat as Markdown")
                            .on_activate(
                                busy || self.history_tools.exporting,
                                cx.listener(|this, _, w, cx| {
                                    this.export_saved_chat(Source::VisibleChat, w, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.saved.history-export")
                            .label("Export retained history as Markdown")
                            .on_activate(
                                busy || self.history_tools.exporting,
                                cx.listener(|this, _, w, cx| {
                                    this.export_saved_chat(Source::RetainedHistory, w, cx)
                                }),
                            ),
                    ),
            )
            .child("Copy includes saved prompts and replies from every page, with image names and image comments.");
        if !self.history_tools.loaded_scope && self.history_tools.owner.as_ref() == self.selected.as_ref() {
            if let Some(hit) = self.history_tools.found.as_ref().and_then(|f| f.hit.as_ref()) {
                let reviewed = self.reviewed_history_hit(cx);
                let source = format!("{} · Message {}", hit.role, hit.message_id);
                panel = panel.child(source).child(hit.highlighted_excerpt()).child(
                    Button::new("ordinary.saved.history-open")
                        .label("Show matched message")
                        .on_activate(
                            busy || reviewed.is_none(),
                            cx.listener(move |this, _, w, cx| {
                                if let Some(reviewed) = &reviewed {
                                    this.open_history_hit(reviewed.clone(), w, cx)
                                }
                            }),
                        ),
                );
            }
        }
        panel.child(self.message_source_controls(busy,cx))
            .child(self.chat_archive_controls(busy,cx))
    }
}
