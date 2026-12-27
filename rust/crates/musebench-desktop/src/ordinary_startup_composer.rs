use super::{OrdinaryProfile, OrdinaryStartupView, READ_BUDGET, Section, Selection, ShellIcon};
use std::sync::Arc;
use gpui_kit::component::{ActiveTheme as _, Selectable as _, button::ButtonVariants as _};
use crate::accessibility::DirectButtonActivation;
use gpui_kit::{
    component::{
        button::Button,
        input::{InputEvent, Textarea, TextareaState},
    },
    *,
};
use musebench_platform::ordinary_profile::{ColdComposerError, OrdinarySavedComposer};
use std::time::{Duration, Instant};
#[path = "ordinary_startup_composer_input.rs"]
pub(super) mod input;
use input::{InputKeys, SelectionSnapshot};
use gpui_kit::prelude::FluentBuilder as _;
include!("ordinary_composer_controls.rs");
#[path = "ordinary_startup_composer_prediction.rs"]
mod prediction;
#[path = "ordinary_startup_composer_commands.rs"]
mod commands;
#[path = "ordinary_startup_draft_files.rs"]
mod draft_files;
#[path="ordinary_startup_draft_media.rs"]
mod draft_media;
#[path="ordinary_startup_voice.rs"]
pub(super) mod voice;
#[cfg(all(test,feature="standalone"))]
pub(super) use voice::SpeechCheck;

#[cfg(feature = "standalone")]
fn unsupported_owner_matches(expected: Option<&Selection>, selected: Option<&Selection>, bound: Option<&Selection>) -> bool {
    expected.is_some_and(|owner| owner.task_id.is_some()) && selected == expected && bound == expected
}

#[cfg(feature = "standalone")]
fn retry_request_current(current: Option<&std::rc::Rc<()>>, expected: &std::rc::Rc<()>) -> bool {
    current.is_some_and(|token| std::rc::Rc::ptr_eq(token, expected))
}

#[derive(PartialEq, Eq)]
enum State {
    Empty,
    Loading,
    Ready,
    Saving,
    ReadingFiles,
    Unsupported,
    Stale,
    Unknown,
}
// Only a foreground submit creates this token. Never reconstruct it from
// a saved draft, the active sidebar row, or an application restart.
struct FirstSend {
    owner: Selection,
    profile: std::sync::Weak<OrdinaryProfile>,
    text: String,
}

const DRAFT_HINT: &str = "Ask Muse or type / for commands…";

// Keep follow-ups separate while the verified editor is borrowed by a turn.
struct NextDraft {
    owner: Selection,
    input: Entity<TextareaState>,
    keys: InputKeys,
    toolbar: Option<ToolbarPreview>,
}

fn combined_followup(original: &str, followup: &str) -> Option<String> {
    if followup.is_empty() || followup.contains('\0') { return None; }
    let separator = if original.is_empty() { "" } else { "\n\n" };
    let units = original.encode_utf16().chain(separator.encode_utf16()).chain(followup.encode_utf16());
    (units.take(16_001).count() <= 16_000).then(|| format!("{original}{separator}{followup}"))
}

pub(super) struct Composer {
    next_draft: Option<NextDraft>,
    opening_toolbar: Option<ToolbarPreview>,
    first_send: Option<FirstSend>,
    files: draft_files::Files,
    media: draft_media::Media,
    voice: voice::VoicePane,
    bound: Option<Selection>,
    owner: Option<OrdinarySavedComposer>,
    // Presentation only while verification exclusively holds the draft.
    review_control_labels: Option<(String, String)>,
    // Presentation only. The worker keeps exclusive ownership of the saved draft.
    control_view: Option<musebench_platform::ordinary_profile::ColdDraft>,
    input: Entity<TextareaState>,
    _change: Subscription,
    keys: InputKeys,
    interrupted: Option<SelectionSnapshot>,
    effort_picker: Option<EffortPicker>,
    access_picker: Option<std::rc::Rc<()>>,
    selection_scope: std::rc::Rc<()>,
    #[cfg(feature = "standalone")]
    retry_request: Option<std::rc::Rc<()>>,
    _activation: Subscription,
    suggestion_controls: FocusHandle,
    dismissed_prediction: Option<String>,
    prediction: prediction::Predictions,
    commands: commands::Menu,
    skills: commands::skills::Skills,
    baseline: String,
    mode: String,
    state: State,
    status: String,
    close_review: bool,
    tools_open: bool,
}
impl Composer {
    pub(super) fn accept_error_dismissal(
        &mut self,
        dismissed: musebench_platform::ordinary_profile::SavedErrorDismissal,
    ) {
        if self.state == State::Ready {
            if let Some(owner) = self.owner.as_mut() {
                dismissed.update_composer(owner);
            }
        }
    }
    pub(super) fn speech_recording(&self)->bool{self.voice.recording()}
    #[cfg(test)]
    pub(super) fn saved_chat_controls(&self) -> Option<&(String, String)> {
        self.owner.as_ref()?.chat_controls()
    }
    pub(super) fn saving_control_for(&self, selected: &Option<Selection>) -> bool {
        self.saving_control() && &self.bound == selected
    }
    pub(super) fn saving_control(&self) -> bool {
        self.state == State::Saving && self.review_control_labels.is_some()
    }
    pub(super) fn preview_ready(&self, selected: &Option<Selection>) -> bool {
        self.state == State::Ready && &self.bound == selected && self.owner.is_some()
    }
    pub(super) fn blocks_auto_preview(&self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        !self.input.read(cx).value().trim().is_empty() || self.blocks_mobile_send(window, cx)
    }
    pub(super) fn blocks_mobile_send(&self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.next_draft_pending(window, cx) || self.close_review || self.skills.open() || self.needs_review(window, cx)
            || self.voice.has_input(window, cx) || self.media.editing() || self.media.drop_pending()
    }
    fn next_draft_pending(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.next_draft.as_ref().is_some_and(|d|
            !d.input.read(cx).value().is_empty() || d.keys.composing(&d.input, w, cx))
    }
    pub(super) fn reviewing_close(&self)->bool{self.close_review}
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 6)
                .placeholder(DRAFT_HINT)
        });
        let change = cx.subscribe_in(&input, window, |this, input, event, w, cx| {
            if matches!(event, InputEvent::Change){this.prompt_changed(&input,w,cx);}else if matches!(event,InputEvent::Blur){this.dismiss_prompt_hint(&input);}
            if matches!(event, InputEvent::Change) {
                let value = input.read(cx).value();
                this.composer.commands.edited(&value);
                this.composer.skills.edited(&value);
                this.composer.interrupted = None;
                this.composer.selection_scope = std::rc::Rc::new(());
                cx.notify();
            } else if matches!(event, InputEvent::Focus | InputEvent::Blur) {
                cx.notify();
            }
        });
        let keys = InputKeys::new(&input, window, cx, |view, field, key, w, cx| {
            view.composer.input == *field && view.composer_shortcut(key, w, cx)
        });
        let activation = cx.observe_window_activation(window, |view, w, cx| {
            if !w.is_window_active() {
                view.composer.interrupted = None;
                view.composer.selection_scope = std::rc::Rc::new(());
            }
            cx.notify();
        });
        Self {
            files: draft_files::Files::new(window, cx),
            media: draft_media::Media::new(window,cx),
            voice: voice::VoicePane::new(window,cx),
            bound: None,
            opening_toolbar: None,
            next_draft: None,
            first_send: None,
            owner: None,
            review_control_labels: None,
            control_view: None,
            input,
            _change: change,
            keys,
            interrupted: None,
            effort_picker: None,
            access_picker: None,
            selection_scope: std::rc::Rc::new(()),
            #[cfg(feature = "standalone")]
            retry_request: None,
            _activation: activation,
            suggestion_controls: cx.focus_handle(),
            dismissed_prediction: None,
            prediction: Default::default(),
            commands: Default::default(),
            skills: commands::skills::Skills::new(window, cx),
            baseline: String::new(),
            mode: "chat".into(),
            state: State::Empty,
            status: String::new(),
            close_review: false,
            tools_open: false,
        }
    }
    pub(super) fn focus_input(&self, cx: &App) -> Option<FocusHandle> {
        (self.state == State::Ready && !self.close_review && !self.media.editing() && !self.skills.open())
            .then(|| self.input.read(cx).focus_handle(cx))
    }
    pub(super) fn composing(&self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.keys.composing(&self.input, window, cx)
    }
    #[cfg(all(test, feature = "standalone"))]
    pub(super) fn fixture_merged_request(&self, expected: &str, cx: &App) -> bool {
        self.state == State::Ready && self.baseline == "Review the onboarding flow"
            && self.input.read(cx).value().as_ref() == expected
    }
    #[cfg(all(test, feature = "standalone"))]
    pub(super) fn fixture_draft_matches(&self, text: &str, cx: &App) -> bool {
        self.state == State::Ready && self.baseline == text && self.input.read(cx).value().as_ref() == text
    }
    #[cfg(all(test, feature = "standalone"))]
    pub(super) fn fixture_journal_input(&self) -> Option<Entity<TextareaState>> {
        (self.state == State::Ready && self.owner.as_ref()?.view().journal_supported)
            .then(|| self.input.clone())
    }
    pub(super) fn busy(&self) -> bool {
        self.voice.recording() || self.skills.pending() || matches!(self.state, State::Loading | State::Saving | State::ReadingFiles)
    }
    pub(super) fn saving(&self) -> bool {
        self.state == State::Saving
    }
    pub(super) fn needs_review(
        &self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> bool {
        self.state == State::Unknown
            || self.changed_mode()
            || self.input.read(cx).value().as_ref() != self.baseline.as_str()
            || self.composing(window, cx)
    }
    fn changed_mode(&self) -> bool {
        self.owner.as_ref().is_some_and(|owner| {
            let previous=owner.view();
            self.mode!=previous.mode && (!previous.text.is_empty() || previous.attachments)
        })
    }
    fn interrupted_save(
        &self, text: &str, mode: &str, window: &mut Window, cx: &mut Context<OrdinaryStartupView>,
    ) -> bool {
        self.mode != mode || self.input.read(cx).value().as_ref() != text || self.composing(window, cx)
    }
    pub(super) fn arm_first_send(&mut self, owner: &Selection, text: &str, profile: &Arc<OrdinaryProfile>) {
        self.first_send = Some(FirstSend {
            owner: owner.clone(),
            profile: Arc::downgrade(profile),
            text: text.to_owned(),
        });
    }

    pub(super) fn detach(&mut self) {
        self.first_send = None;
        self.tools_open = false;
        self.media.clear_drop();
        self.files.reset_paste();
        if matches!(self.state, State::Loading | State::Saving) {
            self.state = State::Empty;
        }
        self.interrupted = None;
        self.selection_scope = std::rc::Rc::new(());
        self.commands = Default::default();
        self.skills.clear();
        self.prediction.rebind();
        self.voice.reset();
        self.owner = None;
        self.review_control_labels = None;
        self.control_view = None;
        self.bound = None;
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Save,
    ReviewMuse,
    ReviewQueue,
    Journal,
}
impl OrdinaryStartupView {
    pub(super) fn begin_run_review(
        &mut self, w: &mut Window, cx: &mut Context<Self>,
    ) -> Option<(OrdinarySavedComposer, String, String)> {
        if !self.composer_available() || self.busy() || self.temporary_chat.open()
            || self.composer.composing(w, cx) || self.composer.skills.open()
            || self.composer.voice.has_input(w, cx) || self.prompt_queue.dirty(w, cx)
        { return None; }
        let owner = self.composer.owner.take()?;
        self.composer.review_control_labels = owner.chat_controls().cloned();
        let text = self.composer.input.read(cx).value().to_string();
        self.composer.state = State::ReadingFiles;
        Some((owner, text, self.composer.mode.clone()))
    }

    pub(super) fn finish_run_review(
        &mut self, owner: OrdinarySavedComposer, selected: &Selection, text: &str, mode: &str,
        feedback: Option<&str>, unknown: bool, w: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if self.composer.state != State::ReadingFiles || self.composer.bound.as_ref() != Some(selected)
            || self.composer.owner.is_some() { return false; }
        self.composer.review_control_labels = None;
        if unknown {
            self.composer.state = State::Unknown;
            self.composer.status = "Review mark could not be confirmed. Keep this draft and reopen the workspace to check the saved review.".into();
            return false;
        }
        self.composer.owner = Some(owner);
        self.composer.state = State::Ready;
        let Some(feedback) = feedback else { return true };
        if !self.composer_available() || self.selected.as_ref() != Some(selected)
            || self.composer.interrupted_save(text, mode, w, cx) || self.composer.skills.open()
            || self.composer.voice.has_input(w, cx) || self.prompt_queue.dirty(w, cx)
        { return false; }
        let value = if text.is_empty() { feedback.to_owned() } else { format!("{text}\n\n{feedback}") };
        if value.contains('\0') || value.encode_utf16().take(16_001).count() > 16_000 { return false; }
        self.composer.interrupted = None;
        self.composer.input.update(cx, |input, cx| {
            input.replace_all(value, w, cx);
            let end = input.value().len();
            input.set_selected_range(end..end, cx);
            input.focus(w, cx);
            w.notify_text_selection_changed(input.presentation().focus_handle());
        });
        self.composer.status = "Run feedback added to the draft. Review before sending.".into();
        true
    }

    pub(super) fn chat_starters(&self,busy:bool,width:Pixels,w:&mut Window,cx:&mut Context<Self>)->Option<AnyElement>{
        if width<px(560.) || w.viewport_size().height<px(600.) || self.composer.tools_open
            || !self.composer.input.read(cx).value().is_empty() || self.voice_in_progress()
            || self.composer.voice.setup_pending() || self.pending_project_request(cx).is_some()
            || (!self.composer_available() && !self.steady_chat()) {return None;}
        let mut row=div().flex().flex_wrap().items_center().justify_center().gap_2().mt_3();
        for (id,icon,label,prompt) in [
            ("tour",ShellIcon::Layers,"Explore code","Walk me through this project’s architecture, entry points and how to run it locally."),
            ("changes",ShellIcon::FileDiff,"Review changes","Review the current changes for bugs and missing tests. Give me file references and prioritize by impact."),
            ("tests",ShellIcon::Terminal,"Run tests","Identify and run the relevant tests for this project. Summarize failures and suggest the smallest fixes."),
        ]{
            let target=self.selected.clone();
            row=row.child(Button::new(id).ghost().outline().rounded_full().px_3().icon(icon).label(label)
                .tooltip(prompt).accessibility_label(format!("Draft prompt · {label}"))
                .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
                .on_activate(busy,cx.listener(move|v,_,w,cx|{
                    if v.selected==target && v.composer_available() && !v.busy() && !v.voice_in_progress()
                        && v.composer.input.read(cx).value().is_empty() && !v.composer.composing(w,cx)
                    {v.set_command_draft(prompt,w,cx);}
                })));
        }
        let motion=cx.theme().motion.duration_normal;
        Some(if motion.is_zero(){row.into_any_element()}else{
            row.with_animation("chat.starters.in",Animation::new(motion).with_easing(|t|1.-(1.-t).powi(3)),
                |el,t|el.relative().top(px(5.*(1.-t))).opacity(t)).into_any_element()
        })
    }

    pub(super) fn opening_chat_editor(&self) -> bool {
        self.section == Section::Code && self.selected.as_ref().is_some_and(|s| s.task_id.is_some())
            && ((self.loading && self.composer.bound != self.selected && self.messages.is_empty())
                || (self.composer.state == State::Loading && self.composer.bound == self.selected))
    }

    // Retain the normal colors and geometry during short transactions. The
    // existing busy guards still block conflicting mouse and keyboard actions.
    pub(super) fn steady_chat(&self) -> bool {
        self.section == Section::Code && (self.navigation.switching_chat || self.opening_chat_editor() || self.changing_chat_controls())
    }

    pub(super) fn changing_chat_controls(&self) -> bool {
        self.composer.saving_control_for(&self.selected) ||
            (self.composer.preview_ready(&self.selected) && self.composer_access_current())
    }

    fn composer_available(&self) -> bool {
        self.section == Section::Code && !self.opening && !self.closing && !self.has_full_view() && !self.organizing() && !self.workspace_tools_open() && self.feedback.is_none() && !self.plan.open() && !self.project_preview.active()
            && self.document_viewer.is_none() && !self.gallery.open() && !self.session_browser_open() && !self.context_review_open()
            && !self.selected_chat_busy() && !self.composer.close_review && !self.composer.media.editing()
            && !self.composer.media.drop_pending()
            && self.composer.preview_ready(&self.selected)
    }

    pub(super) fn merge_project_request(&mut self, expected: &str, w: &mut Window, cx: &mut Context<Self>) {
        if !self.composer_available() || self.composer.composing(w,cx)
            || self.composer.input.read(cx).value().as_ref() != expected
            || self.composer.commands.waiting() || self.composer.skills.open() { return; }
        let Some(request) = self.pending_project_request(cx) else { return; };
        let combined = if expected.is_empty() { request.to_owned() } else { format!("{expected}\n\n{request}") };
        if combined.encode_utf16().take(16_001).count() > 16_000 {
            self.status="Shorten this draft before adding your project request.".into();
            cx.notify();
            return;
        }
        self.set_command_draft(&combined,w,cx);
        if self.composer.input.read(cx).value().as_ref() == combined {
            self.finish_project_request(w,cx);
        }
    }

    pub(super) fn ensure_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.state == State::Ready && self.composer.bound == self.selected && self.composer.owner.is_some() {
            self.composer.voice.restore_words(&self.selected, window, cx);
            if self.overview.handoff.is_some() {
                let empty=self.composer.baseline.is_empty() && !self.composer.busy()
                    && self.composer.owner.as_ref().is_some_and(|o| !o.view().attachments);
                if empty && !self.composer.needs_review(window,cx) && self.composer_available() {
                    self.merge_project_request("",window,cx);
                }
            }
        }
        let target = self.selected.clone().filter(|o| o.task_id.is_some());
        if self.composer.bound == target
            || self.composer.busy()
            || self.composer.needs_review(window, cx)
        {
            return;
        }
        self.composer.interrupted = None;
        self.composer.selection_scope = std::rc::Rc::new(());
        #[cfg(feature = "standalone")]
        { self.composer.retry_request = None; }
        self.composer.media.clear_drop();
        self.composer.voice.reset();
        self.composer.commands = Default::default();
        self.composer.skills.clear();
        self.composer.owner = None;
        self.composer.files.reset_paste();
        self.composer.bound = target.clone();
        self.composer.tools_open = false;
        self.composer.dismissed_prediction = None;
        self.composer.baseline.clear();
        self.composer
            .input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.composer.status.clear();
        self.composer.close_review = false;
        let Some(target) = target else {
            self.composer.state = State::Empty;
            return;
        };
        let task = target.task_id.as_ref().unwrap().clone();
        self.composer.state = State::Loading;
        let profile = self.saved.profile.clone();
        // Consume the intent once, even on a failed read. A reload may
        // restore text but can never silently repeat a send.
        let first = self.composer.first_send.take().filter(|intent|
            intent.owner == target && intent.profile.ptr_eq(&Arc::downgrade(&profile)));
        let scope = self.composer.selection_scope.clone();
        let requested = target.clone();
        let open = cx.background_executor().spawn(async move {
            OrdinarySavedComposer::open(
                profile,
                &target.project_id,
                &task,
                Instant::now() + READ_BUDGET,
            )
        });
        cx.spawn_in(window, async move |this, cx| {
            let outcome = open.await;
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            while super::local_cli::private_window::chat_enter::holding_editor() {
                cx.background_executor().timer(std::time::Duration::from_millis(15)).await;
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if this.composer.state != State::Loading || this.composer.bound.as_ref() != Some(&requested)
                    || !std::rc::Rc::ptr_eq(&scope, &this.composer.selection_scope) {
                    return;
                }
                if this.selected.as_ref() != Some(&requested) {
                    this.composer.state = State::Empty;
                    this.composer.bound = None;
                    cx.notify();
                    return;
                }
                match outcome {
                    Ok(owner) => {
                        this.accept_saved_draft(owner, window, cx);
                        if let Some(first) = first {
                            if this.composer_available() && this.cli_target().as_ref() == Some(&first.owner)
                                && first.profile.ptr_eq(&Arc::downgrade(&this.saved.profile))
                                && this.composer_matches_send(&first.text, window, cx)
                            {
                                this.send_saved_chat(first.text, window, cx);
                            } else {
                                this.composer.status = "Draft saved. Review it before sending.".into();
                            }
                        }
                    }
                    Err(_) => {
                        this.composer.state = State::Unsupported;
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }
    fn accept_saved_draft(
        &mut self,
        owner: OrdinarySavedComposer,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.opening_toolbar = None;
        self.composer.mode = owner.view().mode.clone();
        self.bind_saved_draft(owner);
        let baseline = &self.composer.baseline;
        self.composer.input.update(cx, |input, cx| {
            if input.value().as_ref() != baseline.as_str() {
                input.set_value(baseline.clone(), window, cx);
            }
        });
    }
    fn bind_saved_draft(&mut self, owner: OrdinarySavedComposer) {
        self.composer.skills.clear();
        self.composer.prediction.rebind();
        self.composer.files.accept(&owner);
        self.composer.media.accept(&owner);
        self.composer.baseline = owner.view().text.clone();
        self.composer.state = State::Ready;
        self.composer.owner = Some(owner);
    }
    pub(super) fn refresh_queue_draft(
        &mut self, next: Option<OrdinarySavedComposer>, transferred: bool,
        w: &mut Window, cx: &mut Context<Self>,
    ) {
        // Queue mutations advance the task revision. Rebasing the composer on
        // that revision must not clear text entered while the write settled.
        if self.composer.bound != self.selected || self.composer.state != State::Ready {
            return;
        }
        let changed = self.composer.needs_review(w, cx);
        let Some(owner) = next else {
            if changed {
                self.composer.state = State::Stale;
                self.composer.status = "The queue was updated. Copy your latest draft edits before reloading.".into();
            } else {
                self.composer.detach();
            }
            return;
        };
        if changed {
            let expected = if transferred {
                owner.view().text.is_empty() && !owner.view().attachments
            } else {
                self.composer.owner.as_ref().is_some_and(|old| old.view() == owner.view())
            };
            if !expected {
                self.composer.state = State::Stale;
                self.composer.status = "The saved draft changed. Copy your latest text before reloading.".into();
                return;
            }
            self.bind_saved_draft(owner);
            self.composer.status = "The queue was updated. Your latest draft edits remain unsaved.".into();
        } else {
            self.accept_saved_draft(owner, w, cx);
            if transferred {
                self.composer.status = "Saved draft added to the paused queue.".into();
                if self.composer.interrupted.is_some() {
                    self.composer.interrupted = SelectionSnapshot::capture(&self.composer, cx);
                }
            }
        }
    }
    fn persist_composer(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        self.save_before_command(action, None, window, cx);
    }
    fn save_before_command(&mut self, action: Action, command: Option<commands::Pending>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.composer_available() || action==Action::Journal && self.background_writes_active()
            || self.composer.composing(window, cx) || self.composer.skills.open()
        {
            return;
        }
        let text = self.composer.input.read(cx).value().to_string();
        if text.encode_utf16().take(16_001).count() > 16_000 || text.contains('\0') {
            self.composer.status =
                "Drafts support up to 16,000 UTF-16 units and cannot contain a null character."
                    .into();
            cx.notify();
            return;
        }
        let Some(mut owner) = self.composer.owner.take() else {
            return;
        };
        let prior = owner.view();
        let mode = self.composer.mode.clone();
        let allowed = match action {
            Action::Save | Action::ReviewMuse | Action::ReviewQueue => text != prior.text || mode!=prior.mode && (!text.is_empty() || prior.attachments),
            Action::Journal => {
                mode == "chat" && prior.journal_supported
                    && !musebench_core::composer_prediction::blank(&text)
            }
        };
        if !allowed {
            self.composer.owner = Some(owner);
            return;
        }
        let requested = self.composer.bound.clone();
        self.composer.state = State::Saving;
        self.composer.status = if action != Action::Journal {
            "Saving draft…"
        } else {
            "Adding saved draft to journal…"
        }
        .into();
        let owners=self.navigation_owners();
        let save = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let result = match action {
                Action::Save | Action::ReviewMuse | Action::ReviewQueue if !owners.is_empty() => owner.save_text_with_owners(&text,&mode,&owners,deadline),
                Action::Save | Action::ReviewMuse | Action::ReviewQueue => owner.save_text(&text, &mode, deadline),
                Action::Journal => owner.submit_journal(&text, deadline),
            };
            (owner, result, text, mode)
        });
        cx.spawn_in(window, async move |this, cx| {
            let (owner, outcome, submitted, mode) = save.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.composer.state != State::Saving || this.composer.bound != requested { return; }
                match outcome {
                    Ok(()) => {
                        // A queued input event can still reach the field between accepting
                        // an action and painting its read-only state. Keep that newer edit
                        // and never continue a command or review from the older snapshot.
                        if this.selected != requested || this.composer.interrupted_save(&submitted, &mode, window, cx)
                        {
                            this.bind_saved_draft(owner);
                            this.composer.interrupted = None;
                            this.composer.status = if action == Action::Journal {
                                "The earlier message was added to the journal. Review the text still in the draft."
                            } else {
                                "The earlier draft was saved. Review your latest edits before continuing."
                            }.into();
                            cx.notify();
                            return;
                        }
                        this.accept_saved_draft(owner,window,cx);
                        this.composer.status=match action {
                            Action::Save=>"Draft saved.",
                            Action::ReviewMuse=>"",
                            Action::ReviewQueue=>"Draft saved. Review it in the saved queue before adding it.",
                            Action::Journal=>"Saved draft added to journal.",
                        }.into();
                        if action==Action::Journal {
                            if this.composer.interrupted.is_some() {
                                this.composer.interrupted = SelectionSnapshot::capture(&this.composer, cx);
                            }
                            this.read_history(false,window,cx);
                        }
                        if action==Action::ReviewMuse { this.send_or_review(submitted.clone(),window,cx); }
                        if action==Action::ReviewQueue && this.composer_available() {
                            this.review_queue_shortcut(&submitted, &mode, window, cx);
                        }
                        if let Some(command) = command {
                            this.continue_saved_command(command, window, cx);
                        }
                    }
                    Err(ColdComposerError::Unknown) => {
                        this.composer.state=State::Unknown;
                        this.composer.status="The save outcome is uncertain. Reopen the workspace to verify the saved draft and journal.".into();
                    }
                    Err(_) => {
                        this.composer.state=State::Stale;
                        this.composer.status="The saved draft changed or could not be updated. Review your text before reloading.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    pub(super) fn discard_and_reload_composer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.composer.busy() || self.composer.files.failed_paste() || self.composer.state == State::Unknown || self.composer.composing(window, cx) {
            return;
        }
        self.composer.bound = None;
        self.composer.selection_scope = std::rc::Rc::new(());
        self.composer.owner = None;
        self.composer.baseline.clear();
        self.composer.state = State::Empty;
        self.composer.status.clear();
        self.composer.close_review = false;
        self.composer
            .input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.ensure_composer(window, cx);
        cx.notify();
    }
    pub(super) fn allow_native_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.allow_native_navigation_inner(window,cx,None)
    }

    // Opening a preview for this exact saved chat leaves the selection and
    // profile in place. All ordinary leave/review gates still apply.
    pub(super) fn allow_same_chat_project_preview(
        &mut self,
        owner:&Selection,
        window:&mut Window,
        cx:&mut Context<Self>,
    )->bool {
        if self.section!=Section::Code || owner.task_id.is_none()
            || self.selected.as_ref()!=Some(owner) || self.saved.sidebar.active.as_ref()!=Some(owner) {return false;}
        self.allow_native_navigation_inner(window,cx,Some(owner))
    }

    fn allow_native_navigation_inner(
        &mut self,
        window:&mut Window,
        cx:&mut Context<Self>,
        _preview_owner:Option<&Selection>,
    )->bool {
        if self.next_draft_pending_navigation(window, cx) { return false; }
        if self.project_text_edit_blocks_close(cx) {return false;}
        if self.composer.files.failed_paste() {
            self.section = Section::Code;
            self.status = "Copy or discard the retained paste review before leaving this chat.".into();
            cx.notify();
            return false;
        }
        self.revoke_reviewed_requests();
        if self.project_preview.active() {
            self.status="Close the project preview before continuing.".into();
            cx.notify();
            return false;
        }
        if !self.leave_local_feedback(window,cx) || !self.leave_plan(window,cx) { return false; }
        if self.composer.composing(window, cx) {
            self.status = "Finish composing the draft before leaving this chat.".into();
            cx.notify();
            return false;
        }
        if self.customize.hooks_dirty(cx) || self.customize.skill_edits(cx) || self.customize.server_edits(cx) || self.customize.plugin_edits(cx) {
            self.status = "Finish or discard your edits before leaving Customize.".into();
            cx.notify();
            return false;
        }
        if self.composer.skills.pending() || self.composer.skills.composing(window, cx) {
            self.status = "Finish the skill catalog review before leaving this chat.".into();
            cx.notify();
            return false;
        }
        if self.import_review.busy() || self.imports.busy() || self.chat_library.deleting() {
            self.status = "Wait for the chat library operation to finish.".into();
            cx.notify();
            return false;
        }
        if self.settings_routes.cancel_login_for_navigation() { self.status="Closing Muse sign-in.".into(); cx.notify(); return false; }
        if self.settings_routes.policy_writing() {self.status="Finishing the settings change.".into();cx.notify();return false;}
        if !self.action_edit_allows_navigation(window,cx) { return false; }
        if self.side_draft_pending(cx) {
            self.section=Section::Code; self.status="Create the side chat or discard its starting draft before leaving.".into(); cx.notify(); return false;
        }
        if self.composer.voice.has_input(window,cx) {
            self.section=Section::Code; self.status="Save or clear the transcript before leaving this chat.".into(); cx.notify(); return false;
        }
        if !self.lesson_allows_navigation(window,cx) { return false; }
        if self.composer.media.editing() {
            self.section=Section::Code; self.status="Save or discard the image edits first.".into(); cx.notify(); return false;
        }
        if self.section == Section::Finance && !self.finance.leave_muse() {
            self.status = "Stopping the Finance question or file selection before leaving.".into();cx.notify();return false;
        }
        if self.schedule_pane.editor_active() {
            self.section=Section::Code; self.status="Save or discard the schedule edit before leaving this project.".into(); cx.notify(); return false;
        }
        if !self.goal_allows_navigation(window,cx,false) {return false;}
        if !self.guidance_allows_navigation(window,cx,false) {return false;}
        if self.shelf.dirty(window,cx){self.section=Section::PromptShelf;self.status="Save or discard the prompt edits first.".into();cx.notify();return false;}
        if self.prompt_queue.dirty(window,cx) {
            self.section=Section::Code;self.status="Save or discard the queued text edit before leaving this chat.".into();cx.notify();return false;
        }
        if self.composer.needs_review(window, cx) {
            self.section = Section::Code;
            self.status = if self.composer.state == State::Unknown {
                "Reopen this workspace to verify the last save."
            } else {
                "Save or discard this draft before leaving the selected chat."
            }
            .into();
            cx.notify();
            return false;
        }
        if self.review_site_edit(window, cx) || self.review_space_edit(window, cx) { return false; }
        if self.work.has_unsaved() {
            self.section = Section::Work;
            self.status = "Save or discard the Work edit before leaving it.".into();
            cx.notify();
            return false;
        }
        #[cfg(feature="standalone")]
        if !_preview_owner.is_some_and(|owner|self.retain_browser_for_project_preview(owner,cx))
            && !self.leave_session_browser(cx) { return false; }
        self.composer.interrupted = None;
        self.composer.selection_scope = std::rc::Rc::new(());
        self.composer.skills.clear();
        true
    }
    #[cfg(feature="standalone")]
    pub(super) fn ready_to_hide_window(&mut self,window:&mut Window,cx:&mut Context<Self>)->bool {
        if self.next_draft_pending_navigation(window, cx) { return false; }
        if self.project_text_edit_blocks_close(cx) {return false;}
        if self.spaces.as_ref().is_some_and(|spaces|spaces.recovery_busy()) {
            self.status="Wait for private Spaces draft recovery before hiding MuseBench.".into();
            cx.notify();
            return false;
        }
        if self.spaces.as_ref().is_some_and(|spaces|spaces.archive_busy()) {
            self.status="Wait for the detached Spaces archive operation to finish before hiding MuseBench.".into();
            cx.notify();
            return false;
        }
        if let Some(sites) = self.sites.as_mut().filter(|s| s.generation.busy()) {
            sites.generation.stop();
            self.status = "Waiting for Sites to finish cleanup. Try again when it finishes.".into();
            cx.notify();
            return false;
        }
        if let Some(stop) = self.navigation.activity_project_stop() {
            self.navigation.stop_project_command(&stop);
            self.status = "Stopping the project command before hiding MuseBench…".into();
            cx.notify();
            return false;
        }
        self.revoke_reviewed_requests();
        if self.project_preview.active() {
            if self.checkpoints.writing {
                self.status="Wait for the checkpoint write to finish.".into();
                cx.notify();
                return false;
            }
            self.stop_project_preview(window,cx);
            if self.project_preview.active(){return false;}
        }
        if self.plan.composing(window, cx) || self.composer.composing(window, cx) || self.composer.skills.composing(window, cx)
            || self.prompt_queue.composing(window, cx) {
            self.status = "Finish composing text before hiding the window.".into();
            cx.notify();
            return false;
        }
        if self.navigation.writing {self.status="Wait for the project operation to finish.".into();cx.notify();return false;}
        if !self.leave_session_browser(cx) { return false; }
        if self.composer.skills.pending() { self.status="Finish the skill catalog review first.".into();cx.notify();return false; }
        if self.temporary_chat.stop_for_close() {
            self.status="Waiting for temporary chat cleanup.".into(); cx.notify(); return false;
        }
        if self.import_review.busy() || self.imports.busy() || self.chat_library.deleting() { self.status="Finish the chat library operation before closing this window.".into(); cx.notify(); return false; }
        if self.finance.modal_active(){self.status="Finish the file selection before closing this window.".into();cx.notify();return false;}
        if self.document_viewer.is_some(){self.close_document(window,cx);}
        self.dismiss_live_voice(window, cx);
        let speech_stopping=self.composer.voice.stop();
        let personal_closed=self.personal_browser.close(cx);
        if let Some(sites)=self.sites.as_mut().filter(|s|s.preview.active()){
            sites.preview.request_close(false,cx);
            return false;
        }
        !speech_stopping && personal_closed && self.document_viewer.is_none()
    }
    pub(super) fn request_native_window_close(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        #[cfg(feature = "standalone")]
        { self.close_or_hide(w, cx) }
        #[cfg(not(feature = "standalone"))]
        { self.allow_native_close(w, cx) }
    }

    pub(super) fn allow_native_close(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.next_draft_pending_navigation(window, cx) { return false; }
        if self.project_text_edit_blocks_close(cx) {return false;}
        if self.review_disconnected_close(cx) { return false; }
        if self.composer.files.failed_paste() {
            self.section = Section::Code;
            self.status = "Copy or discard the retained paste review before closing this workspace.".into();
            cx.notify();
            return false;
        }
        if self.review_finance_csv_close(window, cx) { return false; }
        if let Some(sites) = self.sites.as_mut().filter(|s| s.generation.busy()) {
            sites.generation.stop();
            self.status = "Waiting for Sites to finish cleanup. Try again when it finishes.".into();
            cx.notify();
            return false;
        }
        if let Some(stop) = self.navigation.activity_project_stop() {
            self.navigation.stop_project_command(&stop);
            self.status = "Stopping the project command. Close again after cleanup finishes.".into();
            cx.notify();
            return false;
        }
        self.revoke_reviewed_requests();
        if self.project_preview.active() {
            if self.checkpoints.writing {
                self.status="Wait for the checkpoint write to finish.".into();
                cx.notify();
                return false;
            }
            self.project_preview.resume_window_close_after_stop();
            self.stop_project_preview(window,cx);
            if self.project_preview.active(){return false;}
        }
        if self.plan.composing(window, cx) || self.composer.composing(window, cx) || self.composer.skills.composing(window, cx)
            || self.prompt_queue.composing(window, cx) {
            self.status = "Finish composing text before closing the window.".into();
            cx.notify();
            return false;
        }
        if self.customize.hooks_dirty(cx) || self.customize.skill_edits(cx) || self.customize.server_edits(cx) || self.customize.plugin_edits(cx) {
            self.status = "Finish or discard your edits in Customize before closing MuseBench.".into();
            cx.notify();
            return false;
        }
        #[cfg(feature="standalone")]
        if !self.leave_session_browser(cx) {return false;}
        if !self.leave_local_feedback(window,cx) || !self.leave_plan(window,cx) {return false;}
        if self.composer.skills.pending() {
            self.status = "Waiting for the skill catalog review to finish.".into();
            cx.notify();
            return false;
        }
        if self.temporary_chat.stop_for_close() {
            self.status="Waiting for temporary chat cleanup.".into(); cx.notify(); return false;
        }
        if self.import_review.busy() || self.imports.busy() || self.chat_library.deleting() {
            self.status="Finish the chat library operation before closing this window.".into();
            cx.notify();
            return false;
        }
        if self.settings_routes.stop_billing_read() {
            self.status = "Waiting for the Muse account operation to close.".into();
            cx.notify();
            return false;
        }
        if let Some(status) = self.composer.prediction.stop_for_close() {
            self.status=status.into();
            cx.notify();
            return false;
        }
        if self.stop_document_dictation(){self.status="Finish dictation and copy or discard unsaved words before closing.".into();cx.notify();return false;}
        if !self.lesson_allows_navigation(window,cx) { return false; }
        if !self.action_edit_allows_navigation(window,cx) { return false; }
        if self.side_draft_pending(cx) {
            self.section=Section::Code; self.status="Create the side chat or discard its starting draft before closing.".into(); cx.notify(); return false;
        }
        if self.composer.media.editing() {
            self.section=Section::Code; self.status="Save or discard the image edits first.".into(); cx.notify(); return false;
        }
        #[cfg(feature="standalone")]
        if !self.personal_browser.close(cx) {
            self.status="Waiting for the Personal browser to finish closing.".into();cx.notify();return false;
        }
        if !self.schedule_runtime_allows_close(window,cx) { return false; }
        self.dismiss_live_voice(window, cx);
        if self.composer.voice.stop() {
            self.section=Section::Code; self.status="Stopping dictation before closing.".into(); cx.notify(); return false;
        }
        if self.composer.voice.has_input(window,cx) {
            self.section=Section::Code; self.status="Save or clear the transcript before closing.".into(); cx.notify(); return false;
        }
        if self.schedule_pane.pending {self.status="Waiting for the saved schedule operation.".into();cx.notify();return false;}
        if self.schedule_pane.editor_active() {
            self.section=Section::Code; self.status="Save or discard the schedule edit before closing.".into(); cx.notify(); return false;
        }
        if !self.goal_allows_navigation(window,cx,true) {return false;}
        if !self.guidance_allows_navigation(window,cx,true) {return false;}
        if let Some(sites) = self.sites.as_mut().filter(|s| s.preview.active()) {
            sites.preview.request_close(true, cx);
            self.section = Section::Sites;
            cx.notify();
            return false;
        }
        if self.shelf.dirty(window,cx){self.section=Section::PromptShelf;self.status="Save or discard the prompt edits first.".into();cx.notify();return false;}
        if self.prompt_queue.dirty(window,cx){
            self.section=Section::Code;self.status="Save or discard the queued text edit before closing.".into();cx.notify();return false;
        }
        if self.opening {
            #[cfg(feature="standalone")]
            self.personal_pins_export.revoke();
            self.work.revoke_transfer();
            self.closing = true;
            cx.notify();
            return false;
        }
        if self.options.pending {self.status="The chat options are being updated.".into();cx.notify();return false;}
        if self.checkpoints.writing {self.status="Finish or cancel the checkpoint restore before closing.".into();cx.notify();return false;}
        if self.history_tools.exporting {self.status="Finish or cancel the chat export before closing.".into();cx.notify();return false;}
        if self.navigation.writing || self.composer.saving() || self.background_chats.recovery_pending {
            self.status="Wait for the saved chat change to finish before closing.".into(); cx.notify(); return false;
        }
        if self.request_background_shutdown(window,cx) || self.close_connected_muse(window, cx) { return false; }
        if self.local_cli.busy() {
            self.status = "Finish the Muse CLI check before closing.".into();
            cx.notify();
            return false;
        }
        if self.work.stop_legacy_run(){self.status="Stopping the Work request before closing.".into();cx.notify();return false;}
        if self.finance.stop_muse(){
            self.status="Stopping the Finance question before closing.".into();cx.notify();return false;
        }
        if self.finance.modal_active(){
            self.status="Finish or cancel the Finance file selection before closing.".into();
            cx.notify();
            return false;
        }
        if self.settings_routes.policy_writing() || self.customize.pending || self.shelf.writing || self.prompt_queue.writing || self.navigation.writing || self.appearance.writing || self.composer.saving() || self.finance.is_writing() || self.finance.is_busy() || self.work.is_busy()
            || self.sites.as_ref().is_some_and(|sites| sites.ui.busy()) || self.spaces.as_ref().is_some_and(|s|s.busy()) {
            self.status = "An operation is in progress. Wait for its result before closing.".into();
            cx.notify();
            return false;
        }
        if self.review_site_edit(window, cx) || self.review_space_edit(window, cx)
            || self.review_parked_spaces_release(cx) { return false; }
        if self.work.has_unsaved() {
            self.section = Section::Work;
            self.status = "Save or discard the Work edit before closing.".into();
            cx.notify();
            return false;
        }
        #[cfg(feature = "standalone")]
        if !self.finish_billing_windows(window, cx) { return false; }
        if self.composer.needs_review(window, cx) {
            self.section = Section::Code;
            self.composer.interrupted = SelectionSnapshot::capture(&self.composer, cx);
            self.composer.close_review = true;
            self.status = "Review the draft before closing.".into();
            cx.notify();
            return false;
        }
        self.work.close_presenter(window,cx);
        if !self.finish_visual_preview(window,cx) {return false;}
        #[cfg(feature="standalone")] if !self.retire_tray(){return false;}
        self.close_mobile_listener();
        true
    }
    pub(super) fn reviewing_paste_text(&self) -> bool {
        self.composer.files.reviewing_paste()
    }
    pub(super) fn reviewing_image_files(&self) -> bool {
        self.composer.media.drop_pending() || self.composer.media.editing()
    }

    pub(super) fn composer_review_open(&self) -> bool {
        self.composer.commands.waiting() || self.composer.skills.open() || self.composer.media.editing() || self.composer.media.drop_pending()
    }

    pub(super) fn can_recall_prompt(&self, cx: &App) -> bool {
        self.composer_available() && !self.busy() && !self.composer_review_open()
            && self.composer.input.read(cx).value().is_empty()
            && self.composer.baseline.is_empty()
            && self.composer.owner.as_ref().is_some_and(|o| !o.view().attachments)
    }

    pub(super) fn insert_recalled_prompt(&mut self, text: String, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_recall_prompt(cx) || self.composer.blocks_mobile_send(w, cx) { return false; }
        self.composer.input.update(cx, |input, cx| {
            input.replace_all(text, w, cx);
            let end = input.value().len();
            input.set_selected_range(end..end, cx);
            input.focus(w, cx);
            w.notify_text_selection_changed(input.presentation().focus_handle());
        });
        true
    }

    fn ready_followup(&self) -> Option<(&str, &str)> {
        if self.section != Section::Code || self.closing || self.opening || self.workspace_tools_open() || self.feedback.is_some() || self.plan.open() || self.project_preview.active() || self.document_viewer.is_some() { return None; }
        if self.selected != self.composer.bound || self.at_search_hit || self.after.is_some() || self.busy() || self.muse_requires_recovery()
            || self.composer.state != State::Ready || self.composer.mode != "chat" || self.composer.close_review
            || self.composer.voice.recording()
            || !self.appearance.review.as_ref()?.value.show_predictions { return None; }
        let (key, suggestion) = self.composer.owner.as_ref()?.view().prediction.as_ref()?;
        if self.composer.dismissed_prediction.as_ref() == Some(key) { return None; }
        let latest = self.messages.iter().rev().find(|m| matches!(m.role.as_str(), "user" | "assistant")
            && !musebench_core::composer_prediction::blank(&m.text))?;
        if latest.role != "assistant" || key.rsplit_once(':')?.0 != latest.id { return None; }
        Some((key, suggestion))
    }
    fn current_followup(&self, cx: &App) -> Option<(&str, String)> {
        let value = self.composer.input.read(cx).value();
        self.followup_for_value(&value, self.composer.has_command_text(&value), cx)
    }

    fn followup_for_value(&self, value:&str, has_command:bool, cx:&App) -> Option<(&str, String)> {
        if has_command { return None; }
        let (key, local) = self.ready_followup()?;
        let suggestion = self.composer.prediction.text(key, local)?;
        let input = self.composer.input.read(cx);
        if input.has_multiple_selections() || input.selected_range() != (value.len()..value.len()) { return None; }
        let suffix = musebench_core::composer_prediction::suffix(suggestion, value)?;
        Some((key, format!("{value}{suffix}")))
    }
    fn use_followup(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.composer_available() || self.composer.composing(window, cx) { return false; }
        let Some((key, text)) = self.current_followup(cx) else { return false; };
        self.composer.dismissed_prediction = Some(key.to_string());
        if accept {
            self.composer.input.update(cx, |input, cx| {
                input.replace_all(text, window, cx);
                let end = input.value().len();
                input.set_selected_range(end..end, cx);
                input.focus(window, cx);
                window.notify_text_selection_changed(input.presentation().focus_handle());
            });
        } else if self.composer.suggestion_controls.contains_focused(window, cx) {
            self.composer.input.read(cx).focus_handle(cx).focus(window, cx);
        }
        cx.notify();
        true
    }
    pub(super) fn composer_matches_send(&self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        !text.trim().is_empty()
            && self.composer.state == State::Ready && self.composer.bound == self.selected
            && self.selected == self.saved.sidebar.active && self.composer.mode == "chat"
            && self.composer.baseline == text && self.composer.input.read(cx).value().as_ref() == text
            && self.composer.owner.as_ref().is_some_and(|o| {
                let draft = o.view();
                draft.supports_file_turn && !draft.journal_supported && !draft.attachments
                    && draft.text == text && draft.mode == "chat"
            })
            && !self.composer.has_command(cx) && !self.composer.composing(window, cx)
            && !self.voice_in_progress() && !self.composer.files.reviewing_paste()
    }

    fn send_or_review(&mut self, text: String, w: &mut Window, cx: &mut Context<Self>) {
        if self.composer_matches_send(&text, w, cx) {
            self.send_saved_chat(text, w, cx);
        } else {
            self.review_saved_turn(w, cx);
        }
    }

    fn primary_composer_action(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.voice_in_progress() || self.composer.files.reviewing_paste() { return false; }
        if !self.composer_available() || self.composer.composing(window, cx) { return false; }
        if self.submit_command(window, cx) { return true; }
        let Some(owner) = self.composer.owner.as_ref().map(|o| o.view()) else { return false; };
        let text = self.composer.input.read(cx).value();
        let journal = owner.journal_supported && self.composer.mode == "chat";
        let muse = self.cli_target().is_some() && !self.muse_requires_recovery();
        if !owner.supports_file_turn || !(journal || muse) { return false; }
        if musebench_core::composer_prediction::blank(&text) { return true; }
        if journal && self.background_writes_active(){return false;}
        if journal {
            self.persist_composer(Action::Journal, window, cx);
        } else {
            if text.as_ref() != self.composer.baseline.as_str() || self.composer.changed_mode() {
                self.persist_composer(Action::ReviewMuse, window, cx);
            } else {
                self.send_or_review(text.to_string(), window, cx);
            }
        }
        true
    }
    fn can_edit_last_prompt(&self, has_command:bool) -> bool {
        self.composer_available() && !self.busy() && !self.composer_review_open()
            && !has_command && self.selected == self.saved.sidebar.active
            && self.selected.as_ref().and_then(|s| s.task_id.as_ref()).is_some_and(|id|
                self.saved.sidebar.known_tasks().any(|row| &row.id == id && row.mode == "muse"))
    }

    fn edit_last_prompt(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.can_edit_last_prompt(self.composer.has_command(cx)) || self.composer.composing(w, cx) || super::native_composition() {
            return false;
        }
        self.read_last_saved_prompt(w, cx);
        true
    }

    #[cfg(feature = "standalone")]
    fn composer_selection_command(
        &mut self, command: input::SelectionCommand, window:&mut Window, cx:&mut Context<Self>,
    ) -> bool {
        if !self.composer_available() || self.busy() || self.composer_review_open()
            || self.composer.files.reviewing_paste() || self.temporary_chat.open()
            || !window.is_visible() || !window.is_window_active() || self.composer.composing(window,cx)
            || super::shortcuts::native_composition() {
            return false;
        }
        let field=self.composer.input.read(cx);
        if !field.presentation().is_editable(){return false;}
        let value=field.value();
        let Some(selections)=field.selection_ranges_bounded(256) else {return false;};
        let Some(next)=input::next_selection_set(&value,&selections,command) else {
            self.composer.status=match command {
                input::SelectionCommand::Clear=>"There are no additional selections.".into(),
                input::SelectionCommand::PreviousSelected | input::SelectionCommand::NextSelected =>
                    "Select at least two matching occurrences to move between them.".into(),
                _=>"Select matching text or place a single caret in a word. No additional matching occurrence is available.".into(),
            };
            cx.notify();
            return true;
        };
        let applied=self.composer.input.update(cx,|field,cx|{
            if !field.restore_selection_ranges_bounded(&next,256,cx){return false;}
            field.focus(window,cx);
            window.notify_text_selection_changed(field.presentation().focus_handle());
            true
        });
        if applied {
            self.composer.interrupted=None;
            self.composer.selection_scope=std::rc::Rc::new(());
            self.composer.status=if matches!(command,input::SelectionCommand::PreviousSelected | input::SelectionCommand::NextSelected) {
                let active = next[0].0.start;
                let position = next.iter().filter(|(range,_)| range.start < active).count() + 1;
                format!("Selected occurrence {} of {}.",position,next.len())
            } else if next.len()==1 {"One selection.".into()}
                else {format!("{} independent selections.",next.len())};
        }else{
            self.composer.status="This selection could not be verified.".into();
        }
        cx.notify();
        true
    }

    #[cfg(feature = "standalone")]
    fn composer_selection_controls(&self, disabled:bool,cx:&mut Context<Self>)->Div{
        let mut controls=div().flex().flex_wrap().gap_1();
        let field=self.composer.input.read(cx);
        if field.text().len()==0 || field.selected_range().is_empty() && !field.has_multiple_selections() {return controls;}
        let selection=self.selected.clone();
        let entity=self.composer.input.clone();
        let multiple=field.has_multiple_selections();
        for (id,label,command,blocked) in [
            ("ordinary.composer.selection.next","Select next occurrence (Ctrl+D)",input::SelectionCommand::Next,false),
            ("ordinary.composer.selection.skip","Skip occurrence (Ctrl+Shift+D)",input::SelectionCommand::Skip,field.selected_range().is_empty()),
            ("ordinary.composer.selection.previous-selected","Previous selected occurrence",input::SelectionCommand::PreviousSelected,!multiple || field.selected_range().is_empty()),
            ("ordinary.composer.selection.next-selected","Next selected occurrence",input::SelectionCommand::NextSelected,!multiple || field.selected_range().is_empty()),
            ("ordinary.composer.selection.clear","Clear extra selections",input::SelectionCommand::Clear,!multiple),
        ]{
            let selection=selection.clone();
            let entity=entity.clone();
            let icon = match command {
                input::SelectionCommand::Next => ShellIcon::CopyPlus,
                input::SelectionCommand::Skip => ShellIcon::SkipForward,
                input::SelectionCommand::PreviousSelected => ShellIcon::ChevronUp,
                input::SelectionCommand::NextSelected => ShellIcon::ChevronDown,
                input::SelectionCommand::Clear => ShellIcon::X,
            };
            controls=controls.child(Button::new(id).ghost().icon(icon).tooltip(label)
                .accessibility_label(label).on_activate(disabled||blocked,
                cx.listener(move|v,_,w,cx|{
                    if v.selected==selection && v.composer.input==entity {
                        v.composer_selection_command(command,w,cx);
                    }
                })));
        }
        controls
    }
    fn composer_shortcut(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if key.modifiers.platform { return false; }
        if key.key == "v" && key.modifiers.control && !key.modifiers.alt && !key.modifiers.shift {
            #[cfg(feature = "standalone")]
            {
                return self.keyboard_paste(window, cx);
            }
            #[cfg(not(feature = "standalone"))]
            {
                if !self.composer_available() { return false; }
                return self.review_clipboard_text(false, window, cx);
            }
        }
        if !self.composer_available() { return false; }
        #[cfg(feature = "standalone")]
        if key.key=="d" && key.modifiers.control && !key.modifiers.alt {
            return self.composer_selection_command(if key.modifiers.shift {
                input::SelectionCommand::Skip
            }else{input::SelectionCommand::Next},window,cx);
        }
        // Let native multi-caret editing own ordinary navigation, Enter, Tab
        // and Escape. Explicit submission and queue chords remain available.
        if self.composer.input.read(cx).has_multiple_selections()
            && !(key.key == "enter" && key.modifiers.control && !key.modifiers.alt
                || input::queue_key(key))
        {
            return false;
        }
        // A preview may change until recognition finishes. Never queue or
        // dispatch that temporary value through a submit shortcut.
        if self.voice_in_progress() && (input::submit_key(self, key) || input::queue_key(key)) {
            return true;
        }
        if self.composer.files.reviewing_paste() && key.key == "enter" && !key.modifiers.shift {
            return true;
        }
        if key.modifiers.alt {
            if input::last_queue_key(key, self.composer.input.read(cx).selected_range()) {
                return self.edit_last_prompt(window, cx);
            }
            if !input::queue_key(key) { return false; }
            if self.busy() || self.composer.has_command(cx)
                || !self.selected.as_ref().and_then(|s| s.task_id.as_ref()).is_some_and(|id|
                    self.saved.sidebar.known_tasks().any(|row| &row.id == id && row.mode == "muse"))
            { return false; }
            let text = self.composer.input.read(cx).value();
            if self.composer.needs_review(window, cx) {
                self.persist_composer(Action::ReviewQueue, window, cx);
            } else {
                let mode = self.composer.mode.clone();
                self.review_queue_shortcut(&text, &mode, window, cx);
            }
            return true;
        }
        if self.command_key(key, window, cx) { return true; }
        match key.key.as_str() {
            "escape" if self.composer.tools_open && !key.modifiers.shift && !key.modifiers.control => {
                self.composer.tools_open = false;
                cx.notify();
                true
            }
            "tab" | "escape" if !key.modifiers.shift && !key.modifiers.control =>
                self.use_followup(key.key == "tab", window, cx),
            "enter" if input::submit_key(self, key) => {
                self.primary_composer_action(window, cx);
                true
            }
            _ => false,
        }
    }
    #[cfg(feature = "standalone")]
    fn unsupported_recovery_current(
        &self, owner: Option<&Selection>, profile: &std::sync::Arc<musebench_platform::ordinary_profile::OrdinaryProfile>,
        generation: &str, window: &Window,
    ) -> bool {
        self.section == Section::Code && !self.closing && !self.opening && !self.busy()
            && self.composer.state == State::Unsupported
            && unsupported_owner_matches(owner, self.selected.as_ref(), self.composer.bound.as_ref())
            && std::sync::Arc::ptr_eq(&self.saved.profile, profile) && self.saved.generation == generation
            && super::shortcuts::foreground_workspace_focus(window) && !super::native_composition()
    }
    #[cfg(feature = "standalone")]
    fn retry_saved_draft(
        &mut self, expected: Option<&Selection>, profile: &std::sync::Arc<musebench_platform::ordinary_profile::OrdinaryProfile>,
        generation: &str, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.unsupported_recovery_current(expected, profile, generation, window)
            || self.saved.sidebar.active.as_ref() != expected || self.selected_chat_busy()
            || self.composer.composing(window, cx) { return; }
        if self.composer.needs_review(window, cx) {
            self.composer.status = "Unsaved typing is held here. Copy it before reopening this chat; retry will not replace it.".into();
            cx.notify(); return;
        }
        let Some(owner) = expected.cloned() else { return; };
        let Some(task) = owner.task_id.clone() else { return; };
        let held_profile = profile.clone();
        let generation = generation.to_owned();
        let text = self.composer.input.read(cx).value().to_string();
        let input_id = self.composer.input.entity_id();
        let selection_scope = self.composer.selection_scope.clone();
        let request = std::rc::Rc::new(());
        self.composer.retry_request = Some(request.clone());
        self.composer.state = State::Loading;
        self.composer.status.clear();
        let job = cx.background_executor().spawn({
            let profile = held_profile.clone();
            let project = owner.project_id.clone();
            async move { OrdinarySavedComposer::open(profile, &project, &task, Instant::now() + READ_BUDGET) }
        });
        cx.spawn_in(window, async move |view, cx| {
            let result = job.await;
            let _ = view.update_in(cx, |view, w, cx| {
                if !retry_request_current(view.composer.retry_request.as_ref(), &request) { return; }
                view.composer.retry_request = None;
                if view.composer.state != State::Loading || view.composer.bound.as_ref() != Some(&owner) { return; }
                if view.section != Section::Code || view.closing || view.opening
                    || view.selected.as_ref() != Some(&owner) || view.saved.sidebar.active.as_ref() != Some(&owner)
                    || view.saved.generation != generation || !std::sync::Arc::ptr_eq(&view.saved.profile, &held_profile)
                {
                    view.composer.state = State::Unsupported;
                    view.composer.status = "The selected chat or profile changed during retry. Your held text was kept.".into();
                    cx.notify(); return;
                }
                if view.composer.input.entity_id() != input_id
                    || !std::rc::Rc::ptr_eq(&view.composer.selection_scope, &selection_scope)
                    || view.composer.input.read(cx).value().as_ref() != text
                    || view.composer.composing(w, cx) || super::native_composition()
                {
                    view.composer.state = State::Unsupported;
                    view.composer.status = "The held draft or input state changed during retry. Your text was kept; reopen the chat to review it.".into();
                } else {
                    match result {
                        Ok(owner) => { view.accept_saved_draft(owner, w, cx); view.composer.status.clear(); },
                        Err(_) => { view.composer.state = State::Unsupported;
                            view.composer.status = "Saved draft verification is still unavailable. Check the profile and workspace, then retry.".into(); }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn next_draft_pending_navigation(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !self.composer.next_draft_pending(w, cx) { return false; }
        self.section = Section::Code;
        self.status = "Keep or clear your follow-up before leaving this chat.".into();
        cx.notify();
        true
    }

    fn reply_composer(
        &mut self, owner: Selection, status: &'static str, action: Div,
        w: &mut Window, cx: &mut Context<Self>,
    ) -> Div {
        if self.composer.next_draft.as_ref().is_some_and(|d| d.owner != owner) {
            if self.composer.next_draft_pending(w, cx) {
                // Never expose another chat's scratch editor in a late frame.
                return div().flex().items_center().min_h(px(122.)).child(div().flex_1().child(status)).child(action);
            }
            self.composer.next_draft = None;
        }
        if self.composer.next_draft.is_none() {
            let focused = self.composer.input.read(cx).focus_handle(cx).is_focused(w);
            let input = cx.new(|cx| TextareaState::new(w, cx).auto_grow(2, 6)
                .placeholder("Draft a follow-up…"));
            let keys = InputKeys::new(&input, w, cx, |_, _, _, _, _| false);
            let toolbar = self.composer.saved_chat_controls()
                .or(self.composer.review_control_labels.as_ref())
                .map(|(approval, effort)| ToolbarPreview::new(approval, effort, self.composer_restricted(), false))
                .or(self.composer.opening_toolbar);
            if focused && w.is_window_active() && !self.composer.composing(w, cx) {
                input.read(cx).focus_handle(cx).focus(w, cx);
            }
            self.composer.next_draft = Some(NextDraft { owner, input, keys, toolbar });
        }
        let draft = self.composer.next_draft.as_ref().expect("follow-up editor initialized");
        let focused = draft.input.read(cx).focus_handle(cx).is_focused(w);
        let editor = draft.keys.container().child(Textarea::new(&draft.input)
            .appearance(false).bordered(false)
            .accessibility_id("ordinary.followup.input").aria_label("Draft a follow-up"));
        let mut row = div().flex().items_center().gap_1().min_h(px(36.)).child(
            Button::new("ordinary.composer.tools").ghost().rounded(px(16.))
                .icon(ShellIcon::Plus).disabled(true),
        );
        let label = div().id("chat.delivery.status").role(Role::Status).aria_label(status)
            .flex_1().min_w_0().pl_2().text_sm().truncate()
            .text_color(cx.theme().muted_foreground).child(status);
        if let Some(preview) = draft.toolbar {
            let [(_, access), (_, effort)] = preview.buttons(true, cx);
            row = row.child(access.disabled(true)).child(label).child(effort.disabled(true));
        } else {
            row = row.child(label);
        }
        let mic = self.live_mic(&self.composer.input, true, cx).unwrap_or_else(||
            Button::new("ordinary.followup.mic").ghost().rounded_full().w(px(36.)).h(px(36.)).p_0()
                .icon(ShellIcon::Mic).accessibility_label("Dictation available after reply").disabled(true));
        let edge = if focused { cx.theme().primary.opacity(0.64) } else { cx.theme().border };
        div().flex_shrink_0().flex().flex_col().min_h(px(122.)).rounded(px(20.))
            .border_1().border_color(edge).bg(cx.theme().muted).px_3().pt_3().pb_2().gap_1()
            .child(editor).child(div().flex_1()).child(row.child(mic).child(action))
    }

    // Restore only into the same verified chat. If a cancellation or failed
    // send kept the original text, merging must be a deliberate user action.
    fn restore_next_draft(&mut self, explicit: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(draft) = self.composer.next_draft.as_ref() else { return };
        if self.selected.as_ref() != Some(&draft.owner) || self.saved.sidebar.active != self.selected
            || draft.keys.composing(&draft.input, w, cx) || self.composer.composing(w, cx)
            || self.navigation.switching_chat || self.workspace_read_pending()
            || self.busy() || !self.composer_available() || self.voice_in_progress()
            || self.composer.files.reviewing_paste() || self.composer.skills.open()
            || self.composer.commands.waiting() || self.composer.first_send.is_some()
        { return; }
        let focused = draft.input.read(cx).focus_handle(cx).is_focused(w);
        let text = draft.input.read(cx).value();
        if !text.is_empty() {
            let original = self.composer.input.read(cx).value();
            if !explicit && (!original.is_empty() || self.composer.mode != "chat"
                || self.composer.owner.as_ref().is_some_and(|o| o.view().attachments)
                || self.pending_project_request(cx).is_some()) { return; }
            let Some(combined) = combined_followup(&original, &text) else { return };
            self.composer.input.update(cx, |input, cx| {
                input.replace_all(combined.clone(), w, cx);
                let end = input.value().len();
                input.set_selected_range(end..end, cx);
            });
            if self.composer.input.read(cx).value().as_ref() != combined.as_str() { return; }
        }
        self.composer.next_draft = None;
        if (focused || explicit) && w.is_window_active() {
            self.composer.input.read(cx).focus_handle(cx).focus(w, cx);
        }
        cx.notify();
    }

    fn opening_composer(&self, panel: Div, cx: &mut Context<Self>) -> Div {
        let mut row = div().flex().items_center().gap_1().h(px(36.)).child(
            Button::new("ordinary.composer.tools").ghost().rounded(px(16.))
                .icon(ShellIcon::Plus).text_color(cx.theme().foreground).disabled(true),
        );
        if let Some(preview) = self.composer.opening_toolbar {
            for (access, button) in preview.buttons(true, cx) {
                if !access { row = row.child(div().flex_1()); }
                row = row.child(button.disabled(true));
            }
        } else {
            row = row.child(div().flex_1());
        }
        let input = &self.composer.input;
        row = row.children(self.live_mic(input, true, cx));
        if self.composer.opening_toolbar.is_some_and(|preview| preview.send) {
            let send = Button::new("ordinary.saved.composer.review-muse").primary().icon(ShellIcon::ArrowUp)
                .rounded_full().w(px(36.)).h(px(36.)).bg(cx.theme().primary)
                .text_color(cx.theme().primary_foreground).disabled(true);
            row = row.child(Self::composer_transition(send, true, cx));
        } else if let Some(wave) = self.conversation_button(input, true, cx) {
            row = row.child(Self::composer_transition(wave, false, cx));
        }
        #[cfg(all(test, feature = "standalone", debug_assertions))]
        let row = row.on_children_prepainted(super::local_cli::private_window::chat_enter::record_toolbar);
        panel.h(px(122.)).rounded(px(20.)).border_1().border_color(cx.theme().border)
            .bg(cx.theme().muted).px_3().pt_3().pb_2()
            .child(div().flex_1().pl(px(11.)).pr_2().pt_2().text_sm().text_color(cx.theme().muted_foreground)
                .overflow_hidden().whitespace_nowrap().child(DRAFT_HINT))
            .child(row)
    }

    pub(super) fn render_composer(&mut self, busy: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        if let Some((status, action)) = self.inline_progress_composer(window, cx) {
            if let Some(owner) = self.selected.clone() {
                return self.reply_composer(owner, status, action, window, cx);
            }
        }
        self.restore_next_draft(false, window, cx);
        let composing = self.composer.composing(window, cx);
        let focused = self.composer.input.read(cx).focus_handle(cx).is_focused(window);
        let saving_control = self.composer.saving_control_for(&self.selected);
        let editing_busy = self.selected_chat_busy() && !saving_control;
        if !self.composer.close_review {
            if composing || !window.is_window_active() || !window.is_visible()
                || self.composer.skills.open() || self.composer.media.editing()
                || !focused && window.focused(cx).is_some()
            {
                self.composer.interrupted = None;
            } else if editing_busy && focused && self.composer.interrupted.is_none() {
                self.composer.interrupted = SelectionSnapshot::capture(&self.composer, cx);
            } else if !editing_busy {
                if let Some(saved) = self.composer.interrupted.take().filter(|_| !focused) {
                    saved.restore(window, cx);
                }
            }
        }
        let mut panel = div().flex_shrink_0().flex().flex_col().gap_2();
        let owner = self.composer.owner.as_ref().map(|o| o.view())
            .or_else(|| self.composer.control_view.as_ref().filter(|_| saving_control));
        let editable = self.composer.state == State::Ready || saving_control;
        if self.opening_chat_editor() {
            return self.opening_composer(panel, cx);
        }
        if matches!(self.composer.state, State::Empty | State::Loading) {
            return panel;
        }
        if let Some(draft) = self.composer.next_draft.as_ref().filter(|d|
            Some(&d.owner) == self.selected.as_ref() && !d.input.read(cx).value().is_empty()) {
            let input = draft.input.clone();
            let clear = input.clone();
            let can_keep = self.composer_available() && !busy && !composing && !draft.keys.pending()
                && combined_followup(&self.composer.input.read(cx).value(), &input.read(cx).value()).is_some();
            panel = panel.child(div().rounded(px(16.)).bg(cx.theme().background).p_2()
                .child(draft.keys.container().child(Textarea::new(&input).appearance(false).bordered(false)
                    .accessibility_id("ordinary.followup.held").aria_label("Unsent follow-up")))
                .child(div().flex().items_center().gap_1()
                    .child(div().flex_1().text_sm().text_color(cx.theme().muted_foreground).child("Unsent follow-up"))
                    .child(Button::new("ordinary.followup.keep").ghost().compact().label("Add to draft")
                        .on_activate(!can_keep, cx.listener(move |v, _, w, cx| {
                            if v.composer.next_draft.as_ref().is_some_and(|d| d.input == input) {
                                v.restore_next_draft(true, w, cx);
                            }
                        })))
                    .child(Button::new("ordinary.followup.clear").ghost().compact().label("Discard")
                        .on_activate(draft.keys.pending(), cx.listener(move |v, _, w, cx| {
                            if v.composer.next_draft.as_ref().is_some_and(|d|
                                d.input == clear && v.selected.as_ref() == Some(&d.owner)
                                && !d.keys.composing(&d.input, w, cx)) {
                                v.composer.next_draft = None;
                                cx.notify();
                            }
                        })))));
        }
        if self.composer.state == State::Unsupported {
            if self.saved.inputs.worker().is_none() {
                #[cfg(feature = "standalone")]
                {
                    let owner = self.selected.clone();
                    let profile = self.saved.profile.clone();
                    let generation = self.saved.generation.clone();
                    let retry_owner = owner.clone();
                    let retry_profile = profile.clone();
                    let retry_generation = generation.clone();
                    let history_owner = owner.clone();
                    let history_profile = profile.clone();
                    let history_generation = generation.clone();
                    let can_start = owner.as_ref().is_some_and(|s| s.task_id.is_some()
                        && self.saved.sidebar.active.as_ref() == Some(s));
                    return panel
                        .child(div().id("ordinary.composer.unavailable").role(Role::Status)
                            .child("This chat's saved draft could not be verified, so editing is unavailable. Saved messages are shown above when available. This recovery does not modify the original draft or attachments."))
                        .child("You can review the available conversation, then open a separate chat form and enter only the context you choose. No message or draft is copied automatically. Creating a chat is a separate action; no provider request is sent by opening the form.")
                        .child(div().id("ordinary.composer.unavailable.retry-status").role(Role::Status).child(self.composer.status.clone()))
                        .child(Button::new("ordinary.composer.unavailable.retry").label("Retry saved draft verification")
                            .on_activate(busy || !can_start, cx.listener(move |view, _, w, cx| {
                                view.retry_saved_draft(retry_owner.as_ref(), &retry_profile, &retry_generation, w, cx);
                            })))
                        .child(Button::new("ordinary.composer.unavailable.history").label("Go to saved messages")
                            .on_activate(busy || self.messages.is_empty(), cx.listener(move |view, _, w, cx| {
                                if !view.unsupported_recovery_current(history_owner.as_ref(), &history_profile, &history_generation, w)
                                    || view.messages.is_empty() { return; }
                                view.keyboard.history.focus(w, cx);
                            })))
                        .child(Button::new("ordinary.composer.unavailable.new-chat").label("Open separate chat form")
                            .on_activate(busy || !can_start, cx.listener(move |view, _, w, cx| {
                                if !view.unsupported_recovery_current(owner.as_ref(), &profile, &generation, w)
                                    || owner.as_ref().is_none_or(|s| s.task_id.is_none() || view.saved.sidebar.active.as_ref() != Some(s))
                                    || view.navigation.reviewing_navigation() || view.selected_chat_busy()
                                    || !view.allow_native_navigation(w, cx) { return; }
                                // The form remains an explicit user choice. Do not copy the
                                // unverified saved draft or submit a request on this path.
                                view.chat_focus = false;
                                view.navigation.show_new_chat(w, cx);
                                cx.notify();
                            })));
                }
                #[cfg(not(feature = "standalone"))]
                return panel.child("The saved draft could not be verified. Saved messages remain available when readable.");
            }
            return panel.child(
                Button::new("ordinary.native.compose")
                    .label("Write in selected chat")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, window, cx| this.begin_compatibility(window, cx)),
                    ),
            );
        }
        #[cfg(feature = "standalone")]
        if self.composer.media.drop_pending() {
            return self.dropped_images_review(panel, busy || composing, cx);
        }
        // GPUI materializes the rope for each value() call. Reuse this frame's
        // snapshot for display decisions; callbacks still read the live field.
        let value = self.composer.input.read(cx).value();
        let dirty = self.composer.changed_mode() || value.as_ref() != self.composer.baseline.as_str();
        let edge = if focused { cx.theme().primary.opacity(0.64) } else { cx.theme().border };
        panel = panel.min_h(px(122.)).rounded(px(20.)).border_1().border_color(edge)
            .bg(cx.theme().muted).px_3().pt_3().pb_2().gap_1();
        let locked = busy || self.composer.busy() || composing || !editable || self.composer.close_review;
        if let Some(request) = self.pending_project_request(cx) {
            let prior = value.to_string();
            let handoff = self.overview.handoff.clone();
            let dismiss = handoff.clone();
            let too_long = prior.encode_utf16().count() + request.encode_utf16().count()
                + if prior.is_empty() {0} else {2} > 16_000;
            panel = panel.child(div().flex().items_center().gap_2().border_b_1()
                .border_color(cx.theme().border).pb_2()
                .child(div().min_w_0().flex_1().flex().flex_col()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(if too_long {
                        "Shorten your draft to add this request"
                    } else {"Project request"}))
                    .child(div().text_sm().text_color(cx.theme().muted_foreground).truncate().child(request.to_owned())))
                .child(Button::new("ordinary.project.merge").label("Add to draft")
                    .on_activate(locked || editing_busy || too_long,cx.listener(move|v,_,w,cx|{
                        if v.overview.handoff == handoff {v.merge_project_request(&prior,w,cx);}
                    })))
                .child(Button::new("ordinary.project.keep").ghost().icon(ShellIcon::X)
                    .accessibility_label("Keep request in project hub").tooltip("Keep request in project hub")
                    .on_activate(false,cx.listener(move|v,_,_,cx|{
                        if v.overview.handoff == dismiss {v.overview.handoff=None;cx.notify();}
                    }))));
        }
        let mut actions = div().flex().items_center().flex_wrap().min_w_0().gap_1();
        actions = actions.child(self.draft_file_trigger(locked, cx))
            .child(self.clipboard_trigger(locked, cx))
            .child(self.draft_media_trigger(locked, dirty, cx))
            .child(self.voice_trigger(locked, cx));
        let scroll_details = |body: Div| div().id("ordinary.composer.details")
            .max_h(px(320.)).overflow_y_scroll().child(body);
        let mut details = div().flex().flex_col().gap_2();
        details = self.voice_controls(details, locked, cx);
        details = self.draft_media_controls(details, locked || dirty, cx);
        if self.composer.media.editing(){return panel.child(scroll_details(details));}
        let has_command = self.composer.has_command_text(&value);
        details = self.draft_file_controls(details, locked || dirty, cx);
        if owner.as_ref().is_some_and(|d| d.attachments) {
            details = details.child("This draft has saved attachments.");
        }
        if self.selected.as_ref().and_then(|r|r.task_id.as_ref()).is_some_and(|id|self.saved.sidebar.known_tasks().any(|row|&row.id==id && row.mode=="muse")) {
            for (mode,label) in [("chat","Chat"),("plan","Plan")] {
                let selected=self.composer.mode==mode;
                actions=actions.child(Button::new(SharedString::from(format!("ordinary.saved.composer.mode.{mode}")))
                    .ghost().selected(selected).tooltip(label).accessibility_label(label)
                    .icon(if mode == "plan" { ShellIcon::ListChecks } else { ShellIcon::MessageSquare })
                    .on_activate(locked || editing_busy || selected
                        || self.composer.commands.waiting() || self.composer.skills.open(),
                        cx.listener(move|this,_,w,cx|{
                            if this.composer_available() && !this.composer.composing(w, cx)
                                && !this.composer.commands.waiting() && !this.composer.skills.open()
                            { this.composer.mode=mode.into();cx.notify(); }
                        })));
            }
            if self.cli_target().is_some() {
                actions = actions.child(Button::new("ordinary.composer.skills").ghost().icon(ShellIcon::Sparkles).tooltip("Skills").accessibility_label("Skills")
                    .on_activate(locked || self.composer.commands.waiting(),
                        cx.listener(|v, _, w, cx| v.toggle_skill_picker(w, cx))));
            }
            let owner = self.selected.clone();
            actions=actions.child(Button::new("ordinary.saved.queue.last")
                .ghost().icon(ShellIcon::CornerUpLeft)
                .accessibility_label("Edit last paused prompt · Alt+Up").tooltip("Edit last paused prompt · Alt+Up")
                .on_activate(composing || !self.can_edit_last_prompt(has_command), cx.listener(move |v,_,w,cx| {
                    if v.selected == owner { v.edit_last_prompt(w,cx); }
                })));

        }
        // Keep the key-up and current selection in this editor while a
        // journal or queue write refreshes the same task.
        let retaining = self.selected == self.composer.bound && (self.composer.saving() || self.workspace_read_pending());
        let field = Textarea::new(&self.composer.input)
            .appearance(false).bordered(false)
            .accessibility_id("ordinary.saved.composer.input")
            .aria_label("Draft")
            .readonly(!editable || editing_busy)
            .disabled((editing_busy && !retaining) || self.composer.close_review);
        let show_commands = editable && !self.composer.close_review && !editing_busy && !composing && !self.voice_in_progress();
        let mut editor = self.composer.keys.container().relative().child(field).children(self.prompt_hint(&self.composer.input,cx));
        #[cfg(feature = "standalone")]
        {
            // GPUI's native context menu dispatches the input Paste action.
            // Capture it before the field's default clipboard reader, so menu
            // paste uses the same bounded native snapshot and multi-range edit
            // as the keyboard gesture.
            let expected = self.composer.input.clone();
            editor = editor.capture_action(cx.listener(move |v, _: &gpui_kit::base::input::Paste, w, cx| {
                if v.composer.input != expected || !expected.read(cx).focus_handle(cx).is_focused(w) {
                    return;
                }
                // Once the action targets this field, consume it even if the
                // edit is blocked or the native clipboard read is rejected.
                if expected.read(cx).presentation().is_editable() && !v.composer.composing(w,cx) {
                    v.keyboard_paste(w,cx);
                }
                cx.stop_propagation();
            }));
        }
        if show_commands {
            if let Some(picker) = self.skill_picker(cx) {
                editor = editor.child(picker);
            } else if let Some(menu) = self.command_menu(&value,cx) {
                editor = editor.child(menu);
            }
        }
        #[cfg(feature = "standalone")]
        {
            editor = self.voice_editor(&self.composer.input, editor, cx);
            let offered = editable && !busy && !dirty && !composing && !self.voice_in_progress()
                && !self.composer.close_review && self.composer_available();
            panel = panel.child(self.dropped_images_target(editor, offered, cx));
        }
        #[cfg(not(feature = "standalone"))]
        { panel = panel.child(editor); }
        #[cfg(feature = "standalone")]
        if !self.composer.close_review && (editable
            || (self.composer.state == State::ReadingFiles && self.summary_diff_visible())) {
            panel=panel.child(self.composer_selection_controls(
                !editable||busy||editing_busy||composing||!self.composer_available()
                    ||self.composer_review_open()||self.composer.files.reviewing_paste(),cx));
        }
        if show_commands {
            if let Some(continuation) = self.command_continuation(cx) {
                panel = panel.child(continuation);
            }
        }
        let suggesting = focused || self.composer.suggestion_controls.contains_focused(window, cx);
        let suggestion = (suggesting && !composing && window.is_window_active())
            .then(|| self.followup_for_value(&value, has_command, cx)).flatten();
        if let Some((_, suggestion)) = suggestion {
            panel = panel.child(div().id("ordinary.composer.suggestion").role(Role::Status)
                .aria_label(format!("Suggested follow-up: {suggestion}")).child(suggestion))
                .child(div().id("ordinary.composer.suggestion.controls")
                    .track_focus(&self.composer.suggestion_controls).flex().gap_2()
                    .child(Button::new("ordinary.composer.suggestion.accept").label("Use suggestion (Tab)")
                        .on_activate(false, cx.listener(|this, _, w, cx| { this.use_followup(true, w, cx); })))
                    .child(Button::new("ordinary.composer.suggestion.dismiss").label("Dismiss suggestion")
                        .on_activate(false, cx.listener(|this, _, w, cx| { this.use_followup(false, w, cx); }))));
        }
        if !self.composer.status.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.native.draft.status")
                    .role(Role::Status)
                    .aria_label(self.composer.status.clone())
                    .child(self.composer.status.clone()),
            );
        }
        if self.composer.close_review {
            return panel.child(scroll_details(details))
                .child(
                    Button::new("ordinary.native.draft.keep")
                        .label("Keep this window open")
                        .on_activate(
                            false,
                            cx.listener(|this, _, w, cx| {
                                this.composer.close_review = false;
                                #[cfg(feature="standalone")] this.tray.cancel_quit();
                                if let Some(saved) = this.composer.interrupted.take() {
                                    saved.restore(w, cx);
                                }
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.native.draft.discard_exit")
                        .label(if self.composer.state == State::Unknown {
                            "Close and review after reopening"
                        } else {
                            "Discard unsaved draft and exit"
                        })
                        .on_activate(
                            busy,
                            cx.listener(|this, _, window, cx| {
                                if this.composer.close_review && !this.composer.saving() {
                                    if this.review_finance_csv_close(window, cx) || this.review_space_edit(window, cx) || this.review_parked_spaces_release(cx) { return; }
                                    if this.finance.stop_muse() || this.finance.modal_active() || this.finance.is_busy() || this.finance.is_writing() {
                                        this.section = Section::Finance;
                                        this.status = "Wait for the Finance operation to finish before closing.".into();
                                        cx.notify();
                                        return;
                                    }
                                    #[cfg(feature="standalone")] if !this.tray_after_explicit_discard(){return;}
                                    this.close_mobile_listener();
                                    window.remove_window();
                                }
                            }),
                        ),
                );
        }
        if (dirty || self.composer.state == State::Stale) && self.composer.state != State::Unknown {
            actions = actions.child(
                Button::new("ordinary.native.draft.reload").ghost().icon(ShellIcon::Undo2)
                    .tooltip(if dirty { "Discard draft edits and reload" } else { "Reload saved draft" })
                    .accessibility_label(if dirty { "Discard draft edits and reload" } else { "Reload saved draft" })
                    .on_activate(
                        locked || editing_busy,
                        cx.listener(|this, _, window, cx| {
                            this.discard_and_reload_composer(window, cx)
                        }),
                    ),
            );
        }
        if dirty {
            actions = actions.child(
                Button::new("ordinary.draft.save").ghost().icon(ShellIcon::Save)
                    .tooltip("Save draft").accessibility_label("Save draft")
                    .on_activate(
                        locked || editing_busy || self.composer.skills.open(),
                        cx.listener(|this, _, window, cx| {
                            this.persist_composer(Action::Save, window, cx)
                        }),
                    ),
            );
        }
        // Keep the disclosure available when a stale draft needs a reload.
        // The individual tools retain their existing edit and permission gates.
        let tools_open = self.composer.tools_open;
        let owner_at_render = self.selected.clone();
        let label = if tools_open { "Hide message tools" } else { "Add files and show message tools" };
        let toggle = Button::new("ordinary.composer.tools").ghost().rounded(px(16.))
            .icon(if tools_open { ShellIcon::X } else { ShellIcon::Plus })
            .selected(tools_open).tooltip(label).accessibility_label(label)
            .on_activate(composing, cx.listener(move |v, _, w, cx| {
                if v.selected != owner_at_render || v.composer.tools_open != tools_open
                    || v.composer.composing(w,cx) || v.composer.close_review { return; }
                v.composer.tools_open = !tools_open;
                cx.notify();
            }));
        let mut toolbar = div().flex().flex_wrap().items_center().min_h(px(36.)).gap_1().child(toggle);
        if tools_open {
            actions=actions.child(self.project_preview_shortcut(locked||editing_busy,cx));
            actions=actions.child(Button::new("composer.more-tools").ghost().compact()
                .icon(ShellIcon::SlidersHorizontal).tooltip("Chat tools").accessibility_label("Chat tools")
                .on_activate(locked||editing_busy,cx.listener(|v,_,_,cx|{
                    v.composer.tools_open=false;
                    v.chat_tools_expanded=true;
                    v.keyboard.tools_scroll.set_offset(point(px(0.),px(0.)));
                    cx.notify();
                })));
            let duration = cx.theme().motion.duration_normal;
            let revealed = if duration.is_zero() {
                actions.into_any_element()
            } else {
                actions.with_animation("ordinary.composer.tools.enter",
                    Animation::new(duration).with_easing(|t| 1. - (1. - t).powi(3)),
                    |tools, t| tools.relative().left(px(-4. * (1. - t))).opacity(t)
                ).into_any_element()
            };
            toolbar = toolbar.child(revealed);
        } else if self.composer.mode == "plan" {
            toolbar = toolbar.child(div().text_sm().text_color(cx.theme().primary).child("Plan"));
        }
        let mut actions = if !tools_open && !has_command && self.cli_target().is_some()
            && !self.local_cli.connected_muse() && !self.composer.files.reviewing_paste()
        {
            self.chat_control_row(toolbar, locked || editing_busy, cx)
        } else { toolbar.child(div().flex_1()) };
        actions=actions.children(self.live_mic(&self.composer.input,locked||editing_busy,cx))
            .children(self.cancel_dictation_button(&self.composer.input,cx));
        let blank=musebench_core::composer_prediction::blank(&value);
        if blank && !has_command {
            actions=actions.children(self.conversation_button(&self.composer.input,locked||editing_busy,cx)
                .map(|b|Self::composer_transition(b,false,cx)));
        }
        panel=panel.children(self.live_voice_panel(&self.composer.input,cx));
        if self.composer.files.reviewing_paste() && editable {
            return panel.child(actions).child(scroll_details(details));
        }
        if has_command {
            if !self.voice_in_progress() && !self.composer.commands.waiting() && !self.composer.skills.open() {
                actions = actions.child(Button::new("ordinary.draft.command").primary().icon(ShellIcon::Terminal)
                    .label("Use slash command")
                    .on_activate(locked || editing_busy, cx.listener(|v, _, w, cx| {
                        v.primary_composer_action(w, cx);
                    })));
            }
        } else if !blank && !self.voice_in_progress() {
            let journal = owner.as_ref().is_some_and(|v| v.journal_supported) && self.composer.mode == "chat";
            if !journal && self.cli_target().is_some() && owner.as_ref().is_some_and(|draft| draft.supports_file_turn) {
                let empty = value.trim().is_empty();
                actions = actions.child(Self::composer_transition(
                    Button::new("ordinary.saved.composer.review-muse").primary().icon(ShellIcon::ArrowUp)
                        .when(self.steady_chat() && !empty && !self.muse_requires_recovery(), |b|
                            b.bg(cx.theme().primary).text_color(cx.theme().primary_foreground))
                        .rounded(px(18.)).w(px(36.)).h(px(36.))
                        .tooltip(if self.composer.mode == "chat" && !owner.as_ref().is_some_and(|v| v.attachments) {
                            "Send to Muse · shell disabled"
                        } else { "Review before sending" })
                        .accessibility_label(if self.composer.mode == "chat" && !owner.as_ref().is_some_and(|v| v.attachments) {
                            "Send to Muse"
                        } else { "Review before sending" })
                        .on_activate(
                            locked || editing_busy || empty || self.muse_requires_recovery(),
                            cx.listener(|this, _, window, cx| { this.primary_composer_action(window, cx); }),
                        ),
                true,cx));
            }
            if journal {
                actions = actions.child(Self::composer_transition(
                    Button::new("ordinary.journal.send").primary().icon(ShellIcon::ArrowUp)
                        .rounded(px(18.)).w(px(36.)).h(px(36.))
                        .tooltip("Add to journal")
                        .accessibility_label(if dirty { "Add message to journal" } else { "Add saved draft to journal" })
                        .on_activate(
                            locked || musebench_core::composer_prediction::blank(&value),
                            cx.listener(|this, _, window, cx| { this.primary_composer_action(window, cx); }),
                        ),
                true,cx));
            }
        }
        // A run verification temporarily borrows the draft. Reserve the
        // normal voice/send row so the review viewport stays the same height.
        if self.summary_diff_visible() {
            actions = actions.min_h(px(36.));
        }
        #[cfg(all(test, feature = "standalone", debug_assertions))]
        let actions = actions.on_children_prepainted(|bounds, window, cx| {
            super::local_cli::private_window::chat_enter::record_toolbar(bounds.clone(), window, cx);
            voice::remember_voice_actions(bounds, window, cx);
        });
        panel.child(actions).child(scroll_details(details))
    }
}

#[path="ordinary_composer_document_feedback.rs"] mod document_feedback;

#[cfg(all(test, feature = "standalone"))]
mod unsupported_recovery_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn followup_preserves_failed_prompt_and_obeys_draft_budget() {
        assert_eq!(combined_followup("", "try again").as_deref(), Some("try again"));
        assert_eq!(combined_followup("first", "second").as_deref(), Some("first\n\nsecond"));
        assert_eq!(combined_followup("", "bad\0text"), None);
        let full = "🧭".repeat(8_000);
        assert!(combined_followup("", &full).is_some());
        assert!(combined_followup("a", &full).is_none());
    }

    #[::core::prelude::v1::test]
    fn retry_request_rejects_late_or_replaced_owner() {
        let first = std::rc::Rc::new(());
        let next = std::rc::Rc::new(());
        assert!(retry_request_current(Some(&first), &first));
        assert!(!retry_request_current(Some(&next), &first));
        assert!(!retry_request_current(None, &first));
    }
    #[::core::prelude::v1::test]
    fn recovery_requires_the_original_selected_and_bound_chat() {
        let chat = Selection { project_id: "project".into(), task_id: Some("chat".into()) };
        let other = Selection { project_id: "project".into(), task_id: Some("other".into()) };
        let project = Selection { project_id: "project".into(), task_id: None };
        assert!(unsupported_owner_matches(Some(&chat), Some(&chat), Some(&chat)));
        assert!(!unsupported_owner_matches(Some(&chat), Some(&other), Some(&chat)));
        assert!(!unsupported_owner_matches(Some(&chat), Some(&chat), Some(&other)));
        assert!(!unsupported_owner_matches(Some(&project), Some(&project), Some(&project)));
        assert!(!unsupported_owner_matches(None, None, None));
    }
}
