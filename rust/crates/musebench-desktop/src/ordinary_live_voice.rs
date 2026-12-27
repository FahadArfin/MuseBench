use gpui_kit::base::input::InputAccessibility;
use gpui_kit::component::input::{Input, InputState};
use musebench_platform::ordinary_profile::LiveVoice;
use std::sync::{Arc as VoiceArc, atomic::Ordering as Order};

include!("ordinary_voice_surface.rs");

fn voice_switch(id:&'static str,label:&'static str,on:bool,cx:&App)->Button{
    let rail=div().w(px(36.)).h(px(20.)).rounded_full().p(px(2.)).flex().items_center()
        .bg(if on {cx.theme().primary} else {cx.theme().border});
    let rail=if on { rail.justify_end() }else{rail.justify_start()};
    Button::new(id).ghost().compact().role(Role::Switch).toggled(on).accessibility_label(label)
        .child(rail.child(div().size(px(16.)).rounded_full().bg(if on{cx.theme().primary_foreground}else{cx.theme().foreground})))
}
struct VoiceSetup {
    key: Entity<InputState>,
    terms: Entity<InputState>,
    stored: bool,
}
// Rebase every cumulative ASR hypothesis on the same selection. A user
// edit, selection move or IME composition relinquishes ownership immediately.
struct DictatedRange {
    original:String,
    range:std::ops::Range<usize>,
    expected:String,
    caret:std::ops::Range<usize>,
}
// Only join boundaries owned by the dictation. Preserve surrounding spaces,
// punctuation and line breaks in the user's original draft verbatim.
fn dictation_separator(left: &str, right: &str) -> &'static str {
    let (Some(a), Some(b)) = (left.chars().next_back(), right.chars().next()) else {
        return "";
    };
    let unspaced = |c| matches!(c,
        '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
        | '\u{ff01}'..='\u{ff60}' | '\u{20000}'..='\u{323af}');
    if a.is_whitespace() || b.is_whitespace() || unspaced(a) || unspaced(b)
        || "([{/‘“".contains(a) || ".,!?;:)]}’”".contains(b) || b == '\'' {
        ""
    } else {
        " "
    }
}
impl DictatedRange {
    fn compose(&self, words:&str)->Option<(String,usize)> {
        let words = words.trim();
        if words.is_empty() || self.range.start > self.range.end { return None; }
        let left=self.original.get(..self.range.start)?;
        let right=self.original.get(self.range.end..)?;
        let before=dictation_separator(left,words);
        let after=dictation_separator(words,right);
        let caret=left.len()+before.len()+words.len();
        let text=format!("{left}{before}{words}{after}{right}");
        (text.encode_utf16().count()<=16000).then_some((text,caret))
    }
    fn apply(&mut self,input:&Entity<TextareaState>,words:Option<&str>,w:&mut Window,cx:&mut App)->bool {
        if input.read(cx).value().as_ref()!=self.expected || input.read(cx).selected_range()!=self.caret ||
           input.read(cx).has_multiple_selections() || input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()) {return false;}
        let (text,caret)=if let Some(words)=words {
            let Some((text,end))=self.compose(words) else{return false};
            (text,end..end)
        } else {(self.original.clone(),self.range.clone())};
        if text!=self.expected || caret!=self.caret {
            input.update(cx,|i,cx|{
                if text!=self.expected {i.set_value(text.clone(),w,cx);}
                i.set_selected_range(caret.clone(),cx);
            });
            self.expected=text;
            self.caret=caret;
        }
        true
    }
}
struct VoiceDraft {
    hosted: bool,
    patch:Option<DictatedRange>,
    input: Entity<TextareaState>,
    owner: Option<Selection>,
    revision: u64,
    control: VoiceArc<LiveVoice>,
    result: Option<Result<String, &'static str>>,
    warning: &'static str,
}
#[derive(Debug, PartialEq)]
enum TranscriptPlacement {
    Applied,
    Changed,
    Review,
}
impl VoiceDraft {
    fn revise(&mut self, words: &str, w: &mut Window, cx: &mut App) -> TranscriptPlacement {
        let Some(patch) = &mut self.patch else { return TranscriptPlacement::Review };
        if patch.apply(&self.input, Some(words), w, cx) {
            return TranscriptPlacement::Applied;
        }
        // An overlong update may follow a shorter preview that did fit.
        // Recover the original selection first, then offer the complete
        // transcript separately. An edit made by the user always wins.
        if !patch.apply(&self.input, None, w, cx) {
            return TranscriptPlacement::Changed;
        }
        self.patch = None;
        self.warning = "Shorten the draft before inserting.";
        TranscriptPlacement::Review
    }
}
impl Drop for VoiceDraft {
    fn drop(&mut self) {
        self.control.cancel.store(true, Order::Release);
    }
}
impl OrdinaryStartupView {
    fn choose_voice_key(&self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.composer.voice.setup else { return };
        let field = form.key.clone();
        let picker = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose a Meta API key (.txt)".into()),
        });
        cx.spawn_in(w, async move |this, cx| {
            let file = match picker.await {
                Ok(Ok(Some(mut paths))) if paths.len() == 1 => paths.remove(0),
                _ => return,
            };
            let contents = cx.background_executor().spawn(async move {
                read_voice_key_file(&file)
            }).await;
            let _ = this.update_in(cx, |s,w,cx| {
                if s.busy() || !s.composer.voice.setup.as_ref().is_some_and(|f|f.key==field)
                    || !field.read(cx).value().is_empty() { return; }
                let key = contents.as_ref().map(|v|v.trim_start_matches('\u{feff}').trim()).unwrap_or("");
                if (10..=2048).contains(&key.len()) && key.bytes().all(|b|b.is_ascii_graphic()) {
                    field.update(cx, |i,cx| i.set_value(key.to_owned(),w,cx));
                    s.composer.voice.setup_notice.clear();
                } else {
                    s.composer.voice.setup_notice = "Choose a text file with only your Meta key.".into();
                }
                cx.notify();
            });
        }).detach();
    }
    fn voice_key_controls(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let voice = &self.composer.voice;
        let muted = cx.theme().muted_foreground;
        let description = "Uses separate Meta credits for both preview and final dictation.";
        let mut group = div()
            .flex()
            .flex_col()
            .gap_2()
            ;
        if let Some(form) = &voice.setup {
            group = group.child(div().text_sm().text_color(muted).child(description));
            let save = Button::new("voice.save").rounded_full()
                .primary()
                .label("Save")
                .on_activate(
                    busy,
                    cx.listener(|s, _, _, cx| {
                        let Some(form) = &s.composer.voice.setup else {
                            return;
                        };
                        let replacing=!form.key.read(cx).value().trim().is_empty();
                        let result = s.saved.profile.save_voice_key(
                            &form.key.read(cx).value(),
                            &form.terms.read(cx).value(),
                        );
                        match result {
                            Ok(()) => {
                                s.composer.voice.setup = None;
                                if replacing{s.composer.voice.autocomplete=false;s.composer.voice.suggestion=None;s.composer.voice.agent_calls=false;}
                                s.composer.voice.setup_notice = "Voice settings saved".into();
                            }
                            Err(e) => s.composer.voice.setup_notice = e.into(),
                        }
                        cx.notify();
                    }),
                );
            let cancel = Button::new("voice.dismiss").rounded_full()
                .ghost()
                .label("Cancel")
                .on_activate(
                    false,
                    cx.listener(|s, _, _, cx| {
                        s.composer.voice.setup = None;
                        s.composer.voice.setup_notice.clear();
                        cx.notify();
                    }),
                );
            let remove = Button::new("voice.remove").rounded_full()
                .ghost()
                .label("Remove voice key")
                .on_activate(
                    busy,
                    cx.listener(|s, _, _, cx| {
                        match s.saved.profile.remove_voice_key() {
                            Ok(()) => {
                                s.composer.voice.setup = None;
                                s.composer.voice.agent_calls=false;s.composer.voice.autocomplete=false;s.composer.voice.suggestion=None;
                                s.composer.voice.setup_notice = "Voice key removed".into();
                            }
                            Err(e) => s.composer.voice.setup_notice = e.into(),
                        }
                        cx.notify();
                    }),
                );
            let buttons = div()
                .flex()
                .items_center()
                .gap_2()
                .flex_wrap()
                .child(save)
                .child(cancel)
                .when(form.stored, |row| row.child(remove));
            let key_label = if form.stored {
                "Voice API key · Leave blank to keep your saved key"
            } else {
                "Voice API key"
            };
            let privacy =
                "Saved in Windows Credential Manager. Vocabulary is sent with each live session.";
            group = group
                .child(div().flex().items_center().justify_between().child(key_label)
                    .when(form.key.read(cx).value().is_empty(), |r|r.child(
                        Button::new("voice.key.file").ghost().compact().label("Import .txt")
                            .on_activate(busy,cx.listener(|s,_,w,cx|s.choose_voice_key(w,cx))))))
                .child(Input::new(&form.key).aria_label("Voice API key"))
                .child("Names and technical terms · Up to 30, separated by commas")
                .child(Input::new(&form.terms).aria_label("Voice vocabulary"))
                .child(div().text_sm().text_color(muted).child(privacy))
                .child(buttons);
        } else {
            group = group.child(
                div().flex().items_center().flex_wrap().gap_2()
                    .child(div().flex_1().min_w(px(160.)).text_sm().text_color(muted).child(description))
                    .child(Button::new("voice.configure").primary().rounded_full()
                        .label("Configure")
                        .on_activate(
                            busy,
                            cx.listener(|s, _, w, cx| {
                                let stored = s.saved.profile.voice_keywords();
                                let key = cx.new(|cx| {
                                    let mut field = InputState::new(w, cx).masked(true);
                                    field.set_accessibility(
                                        InputAccessibility::new(Some(Role::TextInput))
                                            .with_label(Some("Voice API key".into()))
                                            .with_value_exposed(false),
                                    );
                                    field
                                });
                                let terms = cx.new(|cx| {
                                    let mut field = InputState::new(w, cx);
                                    if let Ok(words) = &stored {
                                        field.set_value(words.clone(), w, cx);
                                    }
                                    field
                                });
                                s.composer.voice.setup = Some(VoiceSetup {
                                    key,
                                    terms,
                                    stored: stored.is_ok(),
                                });
                                s.composer.voice.setup_notice.clear();
                                cx.notify();
                            }),
                        ),
                ),
            );
        }
        if voice.setup.is_none() {
            if let Some(name)=["MODEL_API_KEY","META_API_KEY"].into_iter().find(|name|std::env::var_os(name).is_some()){
                group=group.child(div().flex().child(Button::new("voice.import").rounded_full().label(format!("Save {name} on this PC")).on_activate(busy,cx.listener(move|s,_,_,cx|{
                    s.composer.voice.setup_notice=s.saved.profile.import_meta_key(name).err().unwrap_or("Key saved in Windows Credential Manager.").into();
                    cx.notify();
                }))));
            }
            let on=voice.autocomplete;
            group=group.child(div().flex().items_center().gap_2()
                .child(div().flex_1().child("Prompt autocomplete").child(div().text_sm().text_color(muted)
                    .child("Shares up to 240 draft characters with Meta this session. Tab accepts.")))
                .child(voice_switch("voice.autocomplete","Prompt autocomplete",on,cx).on_activate(busy,cx.listener(move|s,_,_,cx|{
                    if !on && s.saved.profile.voice_keywords().is_err(){s.composer.voice.setup_notice="Add a Meta API key first.".into();}
                    else{s.composer.voice.autocomplete=!on;s.composer.voice.suggestion=None;s.composer.voice.setup_notice.clear();}
                    cx.notify();
                }))));
        }
        group.when(!voice.setup_notice.is_empty(), |g| {
            g.child(div().text_sm().child(voice.setup_notice.clone()))
        })
    }

    pub(in crate::ordinary_startup_view) fn dismiss_live_voice(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Some(mut draft) = self.composer.voice.live.take() {
            // A hidden editor can still own the preview. Never patch a
            // rebound composer or overwrite a manual edit or selection.
            let saved = draft.input == self.composer.input && self.composer.preview_ready(&draft.owner);
            #[cfg(feature = "standalone")]
            let connected = draft.owner == self.selected && self.owns_connected_input(&draft.input);
            #[cfg(not(feature = "standalone"))]
            let connected = false;
            if saved || connected {
                if let Some(patch) = draft.patch.as_mut() {
                    patch.apply(&draft.input, None, w, cx);
                }
            }
        } else if self.composer.voice.quick.take().is_none() {
            return false;
        } else {
            self.cancel_voice_login();
        }
        cx.notify();
        true
    }
    // Keep the disabled icons mounted during a quick file read. This only
    // affects rendering. Activation still requires a fresh voice_target.
    fn show_voice_control(&self, input: &Entity<TextareaState>, locked: bool) -> bool {
        self.voice_target().is_some_and(|(target, _)| target == *input)
            || (locked && self.steady_chat() && self.composer.input == *input
                && !self.composer.voice.open && !self.session_browser_open()
                && !self.composer.files.reviewing_paste())
            || (locked && self.loading && self.summary_diff_visible()
                && self.composer.bound == self.selected && self.composer.input == *input
                && !self.composer.voice.open && !self.session_browser_open()
                && !self.composer.files.reviewing_paste())
    }

    fn voice_target(&self) -> Option<(Entity<TextareaState>, u64)> {
        if self.closing
            || self.opening
            || self.composer.voice.recording()
            || self.composer.voice.open
        {
            return None;
        }
        #[cfg(feature = "standalone")]
        if self.session_browser_open() {
            return self.note_voice_target();
        }
        #[cfg(feature = "standalone")]
        if self.local_cli.connected_muse() {
            return self.connected_voice_target().map(|i| (i, 0));
        }
        (self.composer_available() && !self.composer.files.reviewing_paste())
            .then(|| (self.composer.input.clone(), 0))
    }
    pub(in crate::ordinary_startup_view) fn reconcile_live_voice(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Appearance || self.selected_settings_category() != Some("voice")
        {
            self.composer.voice.setup = None;
            self.composer.voice.setup_notice.clear();
        }
        if self.composer.voice.quick.as_ref().is_some_and(|q| q.owner!=self.selected || (!self.appearance.writing && !self.voice_start_current(q))) {
            self.cancel_voice_login();
            self.composer.voice.quick=None;
        }
        if self.composer.voice.call.as_ref().is_some_and(|v|v.owner!=self.selected || self.room_visible() || !self.call_target_valid(v)){
            self.composer.voice.call=None;
        }
        if self.composer.voice.live.as_ref().is_some_and(|v| {
            v.owner != self.selected || self.voice_target() != Some((v.input.clone(), v.revision))
        }) {
            self.dismiss_live_voice(w, cx);
        }
    }
    pub(in crate::ordinary_startup_view) fn live_voice_shortcut(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        self.reconcile_live_voice(w, cx);
        if self.composer.voice.call.is_some(){return false;}
        let Some((input, revision)) = self.voice_target() else {
            return false;
        };
        if let Some(active) = &self.composer.voice.live {
            active.control.finish.store(true, Order::Release);
            cx.notify();
            return true;
        }
        if !w.is_window_active() {return false;}
        if self.voice_setup_needed(&input,revision,None,cx){return true;}
        if input.read(cx).has_multiple_selections() || input.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()){return false;}
        let original=input.read(cx).value().to_string();
        let range=input.read(cx).selected_range();
        let patch=(!self.session_browser_open()).then(|| DictatedRange{expected:original.clone(),original,caret:range.clone(),range});
        self.composer.voice.suggestion=None;
        let Ok(handle) = w.window_handle() else {
            return false;
        };
        let RawWindowHandle::Win32(native) = handle.as_raw() else {
            return false;
        };
        let hwnd = native.hwnd.get();
        let token = VoiceArc::<LiveVoice>::default();
        self.composer.voice.live = Some(VoiceDraft {
            hosted:self.hosted_voice_selected(),
            patch,input,
            revision,
            owner: self.selected.clone(),
            control: token.clone(),
            result: None,
            warning: "",
        });
        let worker = token.clone();
        let profile = self.saved.profile.clone();
        #[cfg(all(test, feature = "standalone", debug_assertions))]
        let probe = self.composer.voice.probe_audio.clone();
        let work = cx.background_executor().spawn(async move {
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            if let Some(wav) = probe {
                return profile.private_dictate_wav(&worker, &wav);
            }
            profile.stream_voice(hwnd, &worker)
        });
        let ticker = token.clone();
        cx.spawn_in(w, async move |this, cx| {
            let mut reveal = VoiceReveal::default();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(50))
                    .await;
                if !this
                    .update_in(cx, |s, w, cx| {
                        s.reconcile_live_voice(w, cx);
                        if let Some(v)=s.composer.voice.live.as_mut().filter(|v|VoiceArc::ptr_eq(&v.control,&ticker)&&v.result.is_none()) {
                            if v.patch.is_some() {
                                let words=ticker.snapshot().words;
                                if !words.trim().is_empty()
                                    && reveal.advance(&words, !cx.theme().motion.duration_normal.is_zero())
                                    && v.revise(&reveal.visible, w, cx) == TranscriptPlacement::Changed {
                                    s.composer.voice.live=None;
                                    cx.notify();
                                    return false;
                                }
                            }
                            cx.notify();
                            true
                        } else {
                            false
                        }
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |s, w, cx| {
                s.reconcile_live_voice(w, cx);
                if let Some(v) = s
                    .composer
                    .voice
                    .live
                    .as_mut()
                    .filter(|v| VoiceArc::ptr_eq(&v.control, &token))
                {
                    if let Ok(words) = &result {
                        let placement = v.revise(words, w, cx);
                        if placement != TranscriptPlacement::Review {
                            if placement == TranscriptPlacement::Applied {
                                v.input.read(cx).focus_handle(cx).focus(w, cx);
                            }
                            s.composer.voice.live = None;
                            cx.notify();
                            return;
                        }
                    } else {
                        if let Some(patch) = &mut v.patch {
                            patch.apply(&v.input, None, w, cx);
                        }
                        v.warning = "";
                    }
                    v.result = Some(result);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
        true
    }
    pub(in crate::ordinary_startup_view) fn live_mic(
        &self,
        input: &Entity<TextareaState>,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        if !self.session_browser_open() {
            if let Some(mic) = self.active_mic(input, cx) { return Some(mic); }
        }
        if self.composer.voice.call.is_some() || self.composer.voice.live.is_some()
            || !self.show_voice_control(input, locked)
        {
            return None;
        }
        let target = input.clone();
        Some(
            Button::new("voice.live.start")
                .ghost().rounded_full().w(px(36.)).h(px(36.)).p_0()
                .icon(ShellIcon::Mic)
                .accessibility_label("Dictate with Muse Voice")
                .when(self.steady_chat(), |b| b.text_color(cx.theme().foreground))
                .tooltip(if self.saved.profile.hosted_voice_available() { "Dictate · Alt+V" } else { "Dictate · Alt+V · Live preview + recording use API credits" })
                .on_activate(
                    locked,
                    cx.listener(move |s, _, w, cx| {
                        if s.voice_target().is_some_and(|(i, _)| i == target) {
                            s.live_voice_shortcut(w, cx);
                        }
                    }),
                ),
        )
    }

    pub(in crate::ordinary_startup_view) fn live_voice_panel(
        &self,
        input: &Entity<TextareaState>,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if let Some(q)=self.composer.voice.quick.as_ref().filter(|q|q.input==*input){
            return Some(self.voice_start_panel(q,cx));
        }
        if let Some(p)=self.composer.voice.call.as_ref().filter(|p|p.input==*input){return Some(self.call_panel(p,cx));}
        let v = self
            .composer
            .voice
            .live
            .as_ref()
            .filter(|v| v.input == *input)?;
        let token = &v.control;
        let frame = token.snapshot();
        let paused = token.paused.load(Order::Acquire);
        let finished = token.finish.load(Order::Acquire);
        let secs = frame.frames * 80 / 1000;
        if v.result.is_none() && !self.session_browser_open() {
            let pause = token.clone();
            let label = if finished { "Finishing dictation" } else if paused { "Resume dictation" }
                else if !frame.listening { "Connecting to Muse" } else { "Pause dictation" };
            let estimate = frame.frames as f64 * 0.08 * 0.36 / 3600.;
            let toggle = Button::new("voice.pause").ghost().rounded_full().compact()
                .label(format!("{}:{:02}", secs/60, secs%60))
                .icon(if finished { ShellIcon::Check } else if paused { ShellIcon::Play } else { ShellIcon::Pause })
                .accessibility_label(label)
                .tooltip(if v.hosted { format!("{label} · Hosted voice") } else { format!("{label} · Preview and recording ≈ ${estimate:.4}") })
                .selected(paused)
                .on_activate(finished || (!frame.listening && !paused), cx.listener(move |_, _, _, cx| {
                    pause.paused.store(!paused, Order::Release);
                    cx.notify();
                }));
            return Some(div().w_full().min_w_0().flex().flex_col().gap_1()
                .child(div().w_full().min_w_0().flex().items_center().gap_2()
                    .child(toggle).child(voice_waveform(frame.waveform, paused, cx)))
                .when(!v.warning.is_empty(), |row|row.child(div().text_sm().child(v.warning)))
                .into_any_element());
        }
        let status = match &v.result {
            Some(Ok(_)) => "Review dictation",
            Some(Err(_)) => "Muse Voice",
            None if finished => "Finishing…",
            None if paused => "Paused",
            None if frame.listening => "Listening",
            None => "Connecting…",
        };
        let mut row = div()
            .flex()
            .items_center()
            .flex_wrap()
            .gap_2()
            .text_sm()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(status))
            .child(div().text_color(cx.theme().muted_foreground).child(format!(
                "{}:{:02}",
                secs / 60,
                secs % 60
            )));
        if v.result.is_none() {
            let pause = token.clone();
            let stop = token.clone();
            row = row
                .child(voice_waveform(frame.waveform, paused, cx))
                .child(div().flex_1())
                .child(
                    Button::new("voice.pause")
                        .ghost().rounded_full()
                        .icon(if paused { ShellIcon::Play } else { ShellIcon::Pause })
                        .accessibility_label(if paused { "Resume dictation" } else { "Pause dictation" })
                        .tooltip(if paused { "Resume dictation" } else { "Pause dictation" })
                        .on_activate(
                            finished || (!frame.listening && !paused),
                            cx.listener(move |_, _, _, cx| {
                                pause.paused.store(!paused, Order::Release);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("voice.finish")
                        .primary().rounded_full()
                        .icon(ShellIcon::Check)
                        .accessibility_label("Finish dictation and keep draft")
                        .tooltip("Finish dictation · Alt+V")
                        .on_activate(
                            finished,
                            cx.listener(move |_, _, _, cx| {
                                stop.finish.store(true, Order::Release);
                                cx.notify();
                            }),
                        ),
                );
        } else if let Some(Ok(words)) = &v.result {
            let insert = token.clone();
            let copy = token.clone();
            row = row.child(div().flex_1()).child(
                Button::new("voice.copy").ghost().rounded_full().icon(ShellIcon::Copy)
                    .tooltip("Copy dictation").accessibility_label("Copy dictation")
                    .on_activate(false, cx.listener(move |s, _, _, cx| {
                        let Some(v) = s.composer.voice.live.as_ref().filter(|draft|
                            VoiceArc::ptr_eq(&draft.control, &copy) && draft.owner == s.selected
                        ) else { return; };
                        if let Some(Ok(words)) = &v.result {
                            cx.write_to_clipboard(ClipboardItem::new_string(words.clone()));
                        }
                    })),
            ).child(
                Button::new("voice.insert")
                    .primary()
                    .label("Insert")
                    .on_activate(
                        words.trim().is_empty(),
                        cx.listener(move |s, _, w, cx| {
                            s.reconcile_live_voice(w, cx);
                            let max = if s.session_browser_open() {
                                4000
                            } else {
                                16000
                            };
                            let Some(v) = s
                                .composer
                                .voice
                                .live
                                .as_mut()
                                .filter(|v| VoiceArc::ptr_eq(&v.control, &insert))
                            else {
                                return;
                            };
                            let Some(Ok(words)) = &v.result else { return };
                            if v.input
                                .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
                            {
                                v.warning = "Finish typing first.";
                                cx.notify();
                                return;
                            }
                            let mut text = v.input.read(cx).value().to_string();
                            if !text.is_empty() && !text.ends_with(char::is_whitespace) {
                                text.push(' ');
                            }
                            text.push_str(words);
                            if text.encode_utf16().count() > max {
                                v.warning = "Shorten the draft before inserting.";
                                cx.notify();
                                return;
                            }
                            let input = v.input.clone();
                            s.composer.voice.live = None;
                            input.update(cx, |i, cx| i.set_value(text, w, cx));
                            cx.notify();
                        }),
                    ),
            );
        }
        let discard = token.clone();
        row = row.child(
            Button::new("voice.discard")
                .ghost().rounded_full()
                .icon(ShellIcon::X)
                .accessibility_label(if v.result.is_some() { "Dismiss" } else { "Cancel dictation" })
                .tooltip(if v.result.is_some() { "Dismiss" } else { "Cancel dictation" })
                .on_activate(
                    false,
                    cx.listener(move |s, _, w, cx| {
                        if s.composer
                            .voice
                            .live
                            .as_ref()
                            .is_some_and(|v| VoiceArc::ptr_eq(&v.control, &discard))
                        {
                            s.dismiss_live_voice(w, cx);
                        }
                    }),
                ),
        );
        let words = match &v.result {
            Some(Ok(text)) => text.clone(),
            Some(Err(e)) => e.to_string(),
            None if v.patch.is_some() => String::new(),
            None if frame.words.is_empty() && v.hosted => "Hosted voice · Audio streams to Meta".into(),
            None if frame.words.is_empty() => "Audio streams to Meta · Voice API credits".into(),
            None => match frame.words.char_indices().rev().nth(179) {
                Some((start, _)) if start > 0 => format!("…{}", &frame.words[start..]),
                _ => frame.words,
            },
        };
        Some(
            div()
                .w_full()
                .flex()
                .flex_col()
                .py_1().px_1().gap_1()
                .child(row)
                .when(frame.frames>0 && !v.hosted,|g|g.child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child(format!("Preview + recording · ≈ ${:.4}",frame.frames as f64*0.08*0.36/3600.))))
                .when(!words.is_empty(),|g|g.child(
                    div()
                        .id("voice.transcript")
                        .max_h(px(132.))
                        .overflow_y_scroll()
                        .text_sm()
                        .child(words),
                ))
                .when(!v.warning.is_empty(), |g| g.child(v.warning))
                .into_any_element(),
        )
    }
}
