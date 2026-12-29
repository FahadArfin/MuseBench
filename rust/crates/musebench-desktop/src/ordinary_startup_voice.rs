use super::*;
use gpui_kit::prelude::FluentBuilder;
use musebench_platform::ordinary_profile::{SavedSpeechReview, SpeechRecoverySource};
#[path = "ordinary_startup_microphone.rs"]
mod microphone;
#[path = "ordinary_hosted_voice.rs"]
mod hosted;
#[cfg(all(test, feature = "standalone"))]
mod private_check {
    include!("ordinary_voice_private_test.rs");
}
#[cfg(all(test, feature = "standalone"))]
pub(in super::super) use private_check::SpeechCheck;

include!("ordinary_live_voice.rs");
include!("ordinary_voice_quick.rs");
include!("ordinary_prompt_completion.rs");
include!("ordinary_conversation.rs");
#[cfg(all(test, feature = "standalone", debug_assertions))]
include!("ordinary_voice_probe.rs");
pub(super) struct VoicePane {
    hosted: hosted::HostedVoice,
    #[cfg(all(test, feature = "standalone", debug_assertions))]
    probe_audio: Option<VoiceArc<[u8]>>,
    quick: Option<std::rc::Rc<VoiceStart>>,
    quick_error:Option<&'static str>,
    headset_ok: bool,
    awaiting_headset: Option<std::rc::Weak<VoiceStart>>,
    live: Option<VoiceDraft>,
    suggestion: Option<PromptSuggestion>,
    autocomplete: bool,
    agent_calls:bool,
    call:Option<CallPane>,
    setup: Option<VoiceSetup>,
    setup_notice: String,
    review: Option<SavedSpeechReview>,
    deferred: Vec<(Selection, String)>,
    words_owner: Option<Selection>,
    generation: std::rc::Rc<()>,
    open: bool,
    text: Entity<TextareaState>,
    confirm: bool,
    page: usize,
    notice: String,
    probing: bool,
    focus: FocusHandle,
    capture: Option<ActiveCapture>,
    availability: Option<String>,
    _changes: Subscription,
}
impl VoicePane {
    pub(super) fn setup_pending(&self)->bool {self.quick.is_some()}
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let text = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(2, 4)
                .placeholder("Type or paste a transcript")
        });
        let changes = cx.subscribe_in(&text, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify()
            }
        });
        Self {
            hosted: Default::default(),
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            probe_audio: None,
            quick:None,quick_error:None,headset_ok:false,awaiting_headset:None,live: None,call:None,suggestion:None,autocomplete:false,agent_calls:false,
            setup: None,
            setup_notice: String::new(),
            review: None,
            deferred: Vec::new(),
            words_owner: None,
            generation: std::rc::Rc::new(()),
            open: false,
            text,
            confirm: false,
            page: 0,
            notice: String::new(),
            probing: false,
            focus: cx.focus_handle(),
            capture: None,
            availability: None,
            _changes: changes,
        }
    }
    pub(super) fn has_input(
        &self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> bool {
        !self.text.read(cx).value().is_empty()
            || self
                .text
                .update(cx, |i, cx| i.marked_text_range(window, cx).is_some())
    }
    fn defer_words(&mut self, binding: Selection, words: String) {
        if !words.is_empty() {
            if let Some((_, prior)) = self.deferred.iter_mut().find(|(owner, _)| owner == &binding) {
                prior.push(' ');
                prior.push_str(&words);
            } else {
                self.deferred.push((binding, words));
            }
        }
    }
    pub(super) fn restore_words(&mut self, selected: &Option<Selection>, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.capture.is_some() { return; }
        if self.words_owner.is_some() && self.words_owner.as_ref() != selected.as_ref() {
            let previous = self.text.read(cx).value().to_string();
            if let Some(binding) = self.words_owner.take() { self.defer_words(binding, previous); }
            self.text.update(cx, |i,cx| i.set_value("",w,cx));
        }
        let Some(index) = self.deferred.iter().position(|(owner, _)| Some(owner) == selected.as_ref()) else { return; };
        if self.has_input(w, cx) { return; }
        let (owner, words) = self.deferred.swap_remove(index);
        self.text.update(cx, |i,cx| i.set_value(words,w,cx));
        self.words_owner = Some(owner);
        self.open = true;
        self.notice = "Unsaved words from an earlier recording are available for review.".into();
    }
    pub(super) fn reset(&mut self) {
        self.hosted.finish(None);
        self.quick=None;self.quick_error=None;self.awaiting_headset=None;
        self.live=None;self.call=None;self.suggestion=None;
        self.generation = std::rc::Rc::new(());
        self.capture.take();
        self.review = None;
        self.open = false;
        self.confirm = false;
        self.page = 0;
        self.notice.clear();
    }
}
fn same_voice_generation(current: &std::rc::Rc<()>, expected: &std::rc::Rc<()>) -> bool {
    std::rc::Rc::ptr_eq(current, expected)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn stale_voice_completion_cannot_claim_rebound_owner() {
    let old = std::rc::Rc::new(());
    let in_flight = old.clone();
    let rebound = std::rc::Rc::new(());
    assert!(same_voice_generation(&old, &in_flight));
    assert!(!same_voice_generation(&rebound, &in_flight));
}
#[derive(Default)]
struct PaidCapture {
    finish: std::sync::atomic::AtomicBool,
    phase: std::sync::atomic::AtomicU8,
}
struct ActiveCapture {
    paid: Option<std::sync::Arc<PaidCapture>>,
    cancel: std::sync::Arc<std::sync::atomic::AtomicBool>,
}
impl Drop for ActiveCapture {
    fn drop(&mut self) {
        self.cancel
            .store(true, std::sync::atomic::Ordering::Release);
    }
}
impl VoicePane {
    pub(super) fn recording(&self) -> bool {
        self.capture.is_some()
    }
    pub(super) fn stop(&mut self) -> bool {
        self.quick=None;self.live=None;self.call=None;
        if let Some(active) = &self.capture {
            active
                .cancel
                .store(true, std::sync::atomic::Ordering::Release);
            self.notice = "Stopping…".into();
            true
        } else {
            false
        }
    }
}
#[derive(Clone, Copy)]
enum SpeechAction {
    Review(SpeechRecoverySource),
    Retain,
    Insert,
    Retire,
    Discard,
}

impl OrdinaryStartupView {
    pub(super) fn show_draft_voice(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.composer.voice.open {
            self.speech_action(SpeechAction::Review(SpeechRecoverySource::Native), w, cx);
        }
    }
    fn speech_action(&mut self, action: SpeechAction, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Code
            || self.closing
            || self.opening
            || self.busy()
            || self.composer.busy()
            || !self.composer_available()
            || !w.is_visible() || !w.is_window_active()
            || self.composer.state != State::Ready
            || self.composer.bound != self.selected
            || self.composer.close_review
            || self.composer.composing(w, cx)
            || self
                .composer
                .voice
                .text
                .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
        {
            return;
        }
        if matches!(action, SpeechAction::Discard) && !self.composer.voice.confirm {
            return;
        }
        let typed = self.composer.voice.text.read(cx).value().to_string();
        let before = self.composer.input.read(cx).value().to_string();
        let mode = self.composer.mode.clone();
        if matches!(action, SpeechAction::Retain) && typed.is_empty() {
            return;
        }
        if matches!(action, SpeechAction::Review(SpeechRecoverySource::Renderer))
            && !typed.is_empty()
        {
            return;
        }
        if matches!(action, SpeechAction::Retire)
            && (before != self.composer.baseline || self.composer.changed_mode())
        {
            return;
        }
        let Some(mut owner) = self.composer.owner.take() else {
            return;
        };
        let mut review = self.composer.voice.review.take();
        let selected = self.composer.bound.clone();
        let generation = self.composer.voice.generation.clone();
        self.composer.voice.open = true;
        self.composer.voice.page = 0;
        self.composer.voice.confirm = false;
        self.composer.state = State::Saving;
        self.composer.voice.notice = "Checking the selected chat…".into();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(10);
            let result = match action {
                SpeechAction::Review(source) => {
                    drop(review.take());
                    owner
                        .review_speech(source, deadline)
                        .map(|saved| review = Some(saved))
                }
                other => review
                    .as_mut()
                    .ok_or(ColdComposerError::Unsupported)
                    .and_then(|saved| match other {
                        SpeechAction::Retain => saved.retain_text(&owner, &typed, deadline),
                        SpeechAction::Insert => saved.insert(&mut owner, &before, &mode, deadline),
                        SpeechAction::Retire => saved.retire_inserted(&owner, deadline),
                        SpeechAction::Discard => saved.discard(&owner, deadline),
                        SpeechAction::Review(_) => unreachable!(),
                    }),
            };
            (owner, review, result, before, mode, typed)
        });
        cx.spawn_in(w,async move|this,cx|{
            let (owner,review,result,before,mode,typed)=job.await;
            let _=this.update_in(cx,|this,w,cx|{
                if this.composer.state != State::Saving || this.composer.bound != selected
                    || !same_voice_generation(&this.composer.voice.generation, &generation) { return; }
                this.composer.voice.review=review;
                this.composer.state=State::Ready;
                let mut interrupted = false;
                if result.is_ok() && matches!(action,SpeechAction::Insert) {
                    interrupted = this.composer.interrupted_save(&before, &mode, w, cx);
                    if interrupted { this.bind_saved_draft(owner); }
                    else { this.accept_saved_draft(owner,w,cx); }
                } else {this.composer.owner=Some(owner);}
                this.composer.voice.notice=match result{
                    Ok(())=>match action{
                        SpeechAction::Review(_)=>if this.composer.voice.review.as_ref().and_then(|s|s.text()).is_some(){"Review the saved transcript."}else{"No speech is saved here for this chat."},
                        SpeechAction::Retain => {
                            let input = &this.composer.voice.text;
                            if input.read(cx).value().as_ref() != typed.as_str()
                                || input.update(cx, |i,cx| i.marked_text_range(w,cx).is_some()) {
                                "The earlier transcript was saved. Your latest changes remain in the transcript editor."
                            } else {
                                input.update(cx, |i,cx| i.set_value("",w,cx));
                                "Transcript saved for this chat."
                            }
                        }
                        SpeechAction::Insert if interrupted =>
                            "Words were added to the saved draft. Your later edits are still here. Review them before saving over the inserted words.",
                        SpeechAction::Insert=>"Words added to the saved draft. Review it before removing the inserted words from recovery.",
                        SpeechAction::Retire=>"Inserted words removed from recovery.",
                        SpeechAction::Discard=>"Reviewed transcript discarded.",
                    },
                    Err(ColdComposerError::Stale)=>{this.composer.state=State::Stale;"The chat or transcript changed. Reload the draft and review the current transcript."},
                    Err(ColdComposerError::Unknown)=>{this.composer.state=State::Unknown;"The change could not be confirmed. Reopen the workspace and review the saved draft and recovered speech."},
                    Err(ColdComposerError::Unsupported)=>"Speech could not be updated. Check the saved source and the space available in this draft.",
                }.into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn probe_speech(&mut self, cx: &mut Context<Self>) {
        if self.composer.voice.probing {
            return;
        }
        self.composer.voice.probing = true;
        let task = cx.background_executor().spawn(async {
            std::thread::spawn(musebench_platform::windows_speech::installed_speech)
                .join()
                .ok()
                .flatten()
        });
        cx.spawn(async move |this, cx| {
            let installed = task.await;
            let _ = this.update(cx, |this, cx| {
                this.composer.voice.probing = false;
                this.composer.voice.availability = Some(match installed {
                    Some(speech) if speech.recognizers == 0 => {
                        "No Windows desktop speech recognizer is installed.".into()
                    }
                    Some(speech) if speech.languages.is_empty() => format!(
                        "{} recognizer(s) installed. Windows did not report a language.",
                        speech.recognizers
                    ),
                    Some(speech) => format!(
                        "Available on this computer · {}",
                        speech.languages.join(", ")
                    ),
                    None => "Windows could not report installed speech recognizers.".into(),
                });
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(in super::super) fn render_voice_settings(
        &self,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let pane = &self.composer.voice;
        let muted=cx.theme().muted_foreground;
        let mut panel = div().id("ordinary.settings.voice").role(Role::Group)
            .aria_label("Voice and dictation").flex().flex_col().gap_3()
            .child(self.preference_status("ordinary.settings.voice.save",busy,cx));
        let hosted = self.hosted_voice_selected();
        if self.saved.profile.hosted_voice_available() && self.saved.profile.voice_keywords().is_err() {
            panel = panel.child(self.hosted_voice_panel(hosted, busy || pane.setup.is_some(), cx));
        }
        if !hosted {
        panel = panel.child(crate::ordinary_startup_view::settings_routes::setting_group(ShellIcon::Mic, "Muse Voice", cx)
            .child(self.voice_key_controls(busy || self.hosted_voice_pending(),cx)));
        match self.saved.profile.voice_budget_status() {
            Ok(status) => {
                let cap = status.cap_dollars;
                let spent = status.committed_dollars;
                let usage = if cap == 0 { 0. } else { (spent / f64::from(cap)).clamp(0., 1.) as f32 };
                let estimate = if cap == 0 {
                    if spent == 0. { "Paused".to_owned() } else { format!("Paused · ${spent:.4} used or reserved") }
                } else {
                    format!("${spent:.4} of ${cap} used or reserved")
                };
                let meter = if status.warning { rgb(0xe6a23a).into() } else { cx.theme().primary };
                panel = panel.child(crate::ordinary_startup_view::settings_routes::setting_group(ShellIcon::CreditCard, "Voice budget", cx)
                    .child(div().flex().items_center().flex_wrap().justify_between().gap_2()
                        .child(div().text_sm().text_color(muted).child("This profile"))
                        .child(div().id("voice.budget.usage").role(Role::Status).text_sm().child(estimate)))
                    .when(cap != 0, |row| row.child(div().w_full().h(px(6.)).rounded_full().overflow_hidden()
                        .bg(cx.theme().muted)
                        .child(div().h_full().w(relative(usage)).rounded_full().bg(meter))))
                    .when(status.warning && cap != 0, |row| row.child(div().text_sm().child("At least 80% of your budget is in use.")))
                    .child(div().flex().flex_wrap().gap_2().children([0u32, 5, 10, 25, 100].into_iter().map(|amount| {
                        Button::new(SharedString::from(format!("voice.budget.{amount}")))
                            .rounded_full().compact()
                            .label(if amount == 0 { "Pause".to_string() } else { format!("${amount}") })
                            .accessibility_label(if amount == 0 { "Pause paid voice".to_owned() } else { format!("Set ${amount} voice cap") })
                            .bg(if status.cap_dollars == amount { cx.theme().primary.opacity(0.15) } else { cx.theme().muted })
                            .text_color(if status.cap_dollars == amount { cx.theme().primary } else { cx.theme().foreground })
                            .selected(status.cap_dollars == amount)
                            .on_activate(busy, cx.listener(move |view, _, _, cx| {
                                view.composer.voice.setup_notice = match view.saved.profile.set_voice_budget_cap(amount) {
                                    Ok(_) => "Voice budget updated".into(), Err(e) => e.into(),
                                };
                                cx.notify();
                            }))
                    })))
                    .child(div().text_sm().text_color(muted)
                        .child("Est. 2¢/min for calls · 0.3¢/min per transcription pass · Suggestions billed separately")));
            }
            Err(error) => panel = panel.child(div().id("voice.budget.error").role(Role::Status).child(error)),
        }
        } else if !pane.setup_notice.is_empty() {
            panel = panel.child(div().text_sm().child(pane.setup_notice.clone()));
        }
        if let Some(review)=self.appearance.review.clone() {
            panel = panel.child(self.call_preferences(busy, cx));
            let enabled=review.value.windows_dictation;
            panel=panel.child(div().flex().flex_wrap().items_center().justify_between().gap_3().py_3()
                .border_t_1().border_color(cx.theme().border)
                .child(div().flex_1().flex().flex_col().gap_1()
                    .child("Windows dictation")
                    .child(div().text_sm().text_color(muted).child("On-device speech recognition.")))
                .child(voice_switch("ordinary.settings.voice.windows", "Windows dictation", enabled, cx)
                    .on_activate(busy || self.appearance.writing || pane.recording(),
                        cx.listener(move|v,_,w,cx|v.save_reviewed_preference(&review,"windowsDictation",
                            if enabled {"off"}else{"on"},w,cx)))));
            if enabled {
                panel=panel.child(div().flex().items_center().flex_wrap().gap_2()
                    .child(Button::new("ordinary.settings.voice.probe").rounded_full().label("Check languages")
                        .on_activate(pane.probing,cx.listener(|this,_,_,cx|this.probe_speech(cx))))
                    .child(div().id("ordinary.settings.voice.status").role(Role::Status).text_sm().text_color(muted)
                        .child(if pane.probing {"Checking…".into()}else{pane.availability.clone().unwrap_or_default()})));
            }
        }
        if self.selected.as_ref().and_then(|v|v.task_id.as_ref()).is_some() {
            panel=panel.child(div().flex().child(Button::new("ordinary.settings.voice.review").rounded_full()
                .label("Open chat microphone").on_activate(busy,
                    cx.listener(|this,_,w,cx|{if this.navigate_local_section(Section::Code,w,cx){
                        this.speech_action(SpeechAction::Review(SpeechRecoverySource::Native),w,cx);
                    }}))));
        }
        panel
    }
    pub(in super::super) fn windows_dictation_enabled(&self) -> bool {
        !self.appearance.writing && self.appearance.review.as_ref().is_some_and(|r|r.value.windows_dictation)
    }
    pub(super) fn voice_trigger(&self, disabled: bool, cx: &mut Context<Self>) -> Button {
        let owner = self.selected.clone();
        Button::new("ordinary.speech.review").ghost().icon(ShellIcon::Mic)
            .tooltip("Voice & dictation").accessibility_label("Voice & dictation")
            .on_activate(disabled || self.composer.voice.call.is_some() || self.composer.voice.live.is_some() || self.composer.voice.open || !self.composer_available() || self.composer_review_open()
                || self.composer.files.reviewing_paste(), cx.listener(move |this, _, w, cx| {
                if this.selected == owner && !this.composer_review_open() && !this.composer.files.reviewing_paste() {
                    this.speech_action(SpeechAction::Review(SpeechRecoverySource::Native), w, cx)
                }
            }))
    }

    pub(super) fn voice_controls(
        &self,
        mut panel: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        use SpeechRecoverySource::{Native, Renderer};
        let pane = &self.composer.voice;
        if !pane.open && pane.text.read(cx).value().is_empty() {
            return panel;
        }
        let mut group = div()
            .id("ordinary.speech.review.panel")
            .track_focus(&pane.focus)
            .role(Role::Group)
            .aria_label("Speech recovery")
            .flex()
            .flex_col()
            .gap_1()
            .child(div().child("Speech recovery"))
            .child(
                div()
                    .flex()
                    .gap_1()
                    .child(
                        Button::new("ordinary.speech.review.native")
                            .label("Review native transcript")
                            .on_activate(
                                disabled,
                                cx.listener(|this, _, w, cx| {
                                    this.speech_action(SpeechAction::Review(Native), w, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("ordinary.speech.review.renderer")
                            .label("Review previous app transcript")
                            .on_activate(
                                disabled || !pane.text.read(cx).value().is_empty(),
                                cx.listener(|this, _, w, cx| {
                                    this.speech_action(SpeechAction::Review(Renderer), w, cx)
                                }),
                            ),
                    ),
            );
        if let Some(request) = pane.capture.as_ref().and_then(|c| c.paid.clone()) {
            use std::sync::atomic::Ordering;
            let phase = request.phase.load(Ordering::Acquire);
            let mut actions = div().flex().gap_2().items_center();
            if matches!(phase, 1 | 2) {
                actions = actions.child(Button::new("ordinary.speech.muse.transcribe")
                    .label(if phase == 1 { "Stop & transcribe" } else { "Transcribe" })
                    .on_activate(request.finish.load(Ordering::Acquire), cx.listener(move |this,_,w,cx| {
                        if w.is_window_active() && this.composer.bound == this.selected
                            && this.composer.voice.capture.as_ref().is_some_and(|active|
                                !active.cancel.load(Ordering::Acquire) && active.paid.as_ref()
                                    .is_some_and(|p| std::sync::Arc::ptr_eq(p,&request))) {
                            request.finish.store(true,Ordering::Release);
                            cx.notify();
                        }
                    })));
            }
            group = group.child(actions.child(Button::new("ordinary.speech.muse.discard")
                .label(if phase == 3 { "Cancel transcription" } else { "Discard" })
                .on_activate(false,cx.listener(|this,_,_,cx|{
                    this.composer.voice.stop();
                    cx.notify();
                }))));
        } else if pane.recording() {
            group = group.child(
                Button::new("ordinary.speech.device.stop")
                    .label("Stop recording")
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.composer.voice.stop();
                            cx.notify();
                        }),
                    ),
            );
        }
        if !pane.text.read(cx).value().is_empty() && (disabled || pane.review.is_none()) {
            group = group
                .child(
                    Textarea::new(&pane.text)
                        .aria_label("Unsaved transcript")
                        .disabled(self.composer.saving() || pane.recording()),
                )
                .child(
                    Button::new("ordinary.speech.clear.pending")
                        .label("Clear unsaved transcript")
                        .on_activate(
                            self.composer.saving() || pane.recording(),
                            cx.listener(|this, _, w, cx| {
                                if !this
                                    .composer
                                    .voice
                                    .text
                                    .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
                                {
                                    this.composer
                                        .voice
                                        .text
                                        .update(cx, |i, cx| i.set_value("", w, cx));
                                    cx.notify();
                                }
                            }),
                        ),
                );
        }
        if let Some(review) = &pane.review {
            if review.source() == Native && (!disabled || pane.text.read(cx).value().is_empty()) {
                group = group.child(self.microphone_controls(
                    disabled || review.inserted() || !pane.text.read(cx).value().is_empty(),
                    cx,
                ));
                group = group
                    .child(
                        Textarea::new(&pane.text)
                            .aria_label("Transcript to keep")
                            .disabled(disabled),
                    )
                    .child(
                        Button::new("ordinary.speech.stash")
                            .label("Save transcript for review")
                            .on_activate(
                                disabled
                                    || review.inserted()
                                    || pane.text.read(cx).value().is_empty(),
                                cx.listener(|this, _, w, cx| {
                                    this.speech_action(SpeechAction::Retain, w, cx)
                                }),
                            ),
                    );
                if !pane.text.read(cx).value().is_empty() {
                    group =
                        group.child(
                            Button::new("ordinary.speech.clear.input")
                                .label("Clear unsaved transcript")
                                .on_activate(
                                    disabled,
                                    cx.listener(|this, _, w, cx| {
                                        if !this.composer.voice.text.update(cx, |i, cx| {
                                            i.marked_text_range(w, cx).is_some()
                                        }) {
                                            this.composer
                                                .voice
                                                .text
                                                .update(cx, |i, cx| i.set_value("", w, cx));
                                            cx.notify();
                                        }
                                    }),
                                ),
                        );
                }
            }
            if let Some(words) = review.text() {
                let units = words.encode_utf16().count();
                // Cap individual GPUI text nodes. The complete text stays available in pages.
                let pages = words.chars().count().div_ceil(1600).max(1);
                let page = pane.page.min(pages - 1);
                let shown = words
                    .chars()
                    .skip(page * 1600)
                    .take(1600)
                    .collect::<String>();
                group = group
                    .child(format!("Saved speech · {units} UTF-16 units"))
                    .child(
                        div()
                            .id("ordinary.speech.words")
                            .aria_label("Saved transcript text")
                            .child(shown),
                    );
                if pages > 1 {
                    group = group.child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                Button::new("ordinary.speech.previous")
                                    .label("Previous transcript page")
                                    .on_activate(
                                        disabled || page == 0,
                                        cx.listener(|this, _, _, cx| {
                                            this.composer.voice.page =
                                                this.composer.voice.page.saturating_sub(1);
                                            cx.notify();
                                        }),
                                    ),
                            )
                            .child(format!("Page {} of {pages}", page + 1))
                            .child(
                                Button::new("ordinary.speech.next")
                                    .label("Next transcript page")
                                    .on_activate(
                                        disabled || page + 1 == pages,
                                        cx.listener(|this, _, _, cx| {
                                            this.composer.voice.page += 1;
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    );
                }
                if review.inserted() {
                    group = group
                        .child(format!(
                            "{} UTF-16 units will stay in recovery.",
                            review.remaining_units()
                        ))
                        .child(
                            Button::new("ordinary.speech.retire")
                                .label("Remove inserted words from recovery")
                                .on_activate(
                                    disabled
                                        || self.composer.input.read(cx).value().as_ref()
                                            != self.composer.baseline.as_str()
                                        || self.composer.changed_mode(),
                                    cx.listener(|this, _, w, cx| {
                                        this.speech_action(SpeechAction::Retire, w, cx)
                                    }),
                                ),
                        );
                } else {
                    group = group.child(
                        Button::new("ordinary.speech.insert")
                            .label("Add to saved draft")
                            .on_activate(
                                disabled,
                                cx.listener(|this, _, w, cx| {
                                    this.speech_action(SpeechAction::Insert, w, cx)
                                }),
                            ),
                    );
                }
                if pane.confirm {
                    group = group.child(
                        div()
                            .flex()
                            .gap_1()
                            .child(
                                Button::new("ordinary.speech.discard.confirm")
                                    .label("Confirm discard saved transcript")
                                    .on_activate(
                                        disabled,
                                        cx.listener(|this, _, w, cx| {
                                            this.speech_action(SpeechAction::Discard, w, cx)
                                        }),
                                    ),
                            )
                            .child(
                                Button::new("ordinary.speech.discard.cancel")
                                    .label("Keep saved transcript")
                                    .on_activate(
                                        disabled,
                                        cx.listener(|this, _, _, cx| {
                                            this.composer.voice.confirm = false;
                                            cx.notify();
                                        }),
                                    ),
                            ),
                    );
                } else {
                    group = group.child(
                        Button::new("ordinary.speech.discard")
                            .label("Discard saved transcript")
                            .on_activate(
                                disabled,
                                cx.listener(|this, _, _, cx| {
                                    this.composer.voice.confirm = true;
                                    cx.notify();
                                }),
                            ),
                    );
                }
            }
        }
        group = group
            .child(
                div()
                    .id("ordinary.speech.notice")
                    .role(Role::Status)
                    .child(pane.notice.clone()),
            )
            .child(
                Button::new("ordinary.speech.hide")
                    .label("Close speech recovery")
                    .on_activate(
                        disabled || !pane.text.read(cx).value().is_empty(),
                        cx.listener(|this, _, _, cx| {
                            this.composer.voice.reset();
                            cx.notify();
                        }),
                    ),
            );
        panel = panel.child(group);
        panel
    }
}
