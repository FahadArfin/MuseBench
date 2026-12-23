use gpui_kit::base::input::InputAccessibility;
use gpui_kit::component::input::{Input, InputState};
use musebench_platform::ordinary_profile::LiveVoice;
use std::sync::{Arc as VoiceArc, atomic::Ordering as Order};

struct VoiceSetup {
    key: Entity<InputState>,
    terms: Entity<InputState>,
    stored: bool,
}
struct VoiceDraft {
    input: Entity<TextareaState>,
    owner: Option<Selection>,
    revision: u64,
    control: VoiceArc<LiveVoice>,
    result: Option<Result<String, &'static str>>,
    warning: &'static str,
}
impl Drop for VoiceDraft {
    fn drop(&mut self) {
        self.control.cancel.store(true, Order::Release);
    }
}
impl OrdinaryStartupView {
    fn voice_key_controls(&self, busy: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let voice = &self.composer.voice;
        let muted = cx.theme().muted_foreground;
        let description = "Mic or Alt+V streams audio to Meta. Live and recorded dictation use this API key only. Muse Code keeps its current billing.";
        let mut group = div()
            .flex()
            .flex_col()
            .gap_2()
            .py_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Muse Voice"))
            .child(div().text_sm().text_color(muted).child(description));
        if let Some(form) = &voice.setup {
            let save = Button::new("voice.save")
                .primary()
                .label("Save")
                .on_activate(
                    busy,
                    cx.listener(|s, _, _, cx| {
                        let Some(form) = &s.composer.voice.setup else {
                            return;
                        };
                        let result = s.saved.profile.save_voice_key(
                            &form.key.read(cx).value(),
                            &form.terms.read(cx).value(),
                        );
                        match result {
                            Ok(()) => {
                                s.composer.voice.setup = None;
                                s.composer.voice.setup_notice = "Voice settings saved".into();
                            }
                            Err(e) => s.composer.voice.setup_notice = e.into(),
                        }
                        cx.notify();
                    }),
                );
            let cancel = Button::new("voice.dismiss")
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
            let remove = Button::new("voice.remove")
                .ghost()
                .label("Remove voice key")
                .on_activate(
                    busy,
                    cx.listener(|s, _, _, cx| {
                        match s.saved.profile.remove_voice_key() {
                            Ok(()) => {
                                s.composer.voice.setup = None;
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
                .child(key_label)
                .child(Input::new(&form.key).aria_label("Voice API key"))
                .child("Names and technical terms · Up to 30, separated by commas")
                .child(Input::new(&form.terms).aria_label("Voice vocabulary"))
                .child(div().text_sm().text_color(muted).child(privacy))
                .child(buttons);
        } else {
            group = group.child(
                div().child(
                    Button::new("voice.configure")
                        .icon(ShellIcon::Mic)
                        .label("Configure Muse Voice")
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
        group.when(!voice.setup_notice.is_empty(), |g| {
            g.child(div().text_sm().child(voice.setup_notice.clone()))
        })
    }

    pub(in crate::ordinary_startup_view) fn dismiss_live_voice(
        &mut self,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.composer.voice.live.take().is_none() {
            return false;
        }
        cx.notify();
        true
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
    pub(in crate::ordinary_startup_view) fn reconcile_live_voice(&mut self) {
        if self.section != Section::Appearance || self.selected_settings_category() != Some("voice")
        {
            self.composer.voice.setup = None;
            self.composer.voice.setup_notice.clear();
        }
        if self.composer.voice.call.as_ref().is_some_and(|v|v.owner!=self.selected || self.voice_target()!=Some((v.input.clone(),v.revision)) || self.room_visible()){
            self.composer.voice.call=None;
        }
        if self.composer.voice.live.as_ref().is_some_and(|v| {
            v.owner != self.selected || self.voice_target() != Some((v.input.clone(), v.revision))
        }) {
            self.composer.voice.live = None;
        }
    }
    pub(in crate::ordinary_startup_view) fn live_voice_shortcut(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        self.reconcile_live_voice();
        if self.composer.voice.call.is_some(){return false;}
        let Some((input, revision)) = self.voice_target() else {
            return false;
        };
        if let Some(active) = &self.composer.voice.live {
            active.control.finish.store(true, Order::Release);
            cx.notify();
            return true;
        }
        let Ok(handle) = w.window_handle() else {
            return false;
        };
        let RawWindowHandle::Win32(native) = handle.as_raw() else {
            return false;
        };
        let hwnd = native.hwnd.get();
        let token = VoiceArc::<LiveVoice>::default();
        self.composer.voice.live = Some(VoiceDraft {
            input,
            revision,
            owner: self.selected.clone(),
            control: token.clone(),
            result: None,
            warning: "",
        });
        let worker = token.clone();
        let profile = self.saved.profile.clone();
        let work = cx
            .background_executor()
            .spawn(async move { profile.stream_voice(hwnd, &worker) });
        let ticker = token.clone();
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(80))
                    .await;
                if !this
                    .update_in(cx, |s, _, cx| {
                        if s.composer.voice.live.as_ref().is_some_and(|v| {
                            VoiceArc::ptr_eq(&v.control, &ticker) && v.result.is_none()
                        }) {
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
            let _ = this.update_in(cx, |s, _, cx| {
                s.composer.voice.dictation_seconds=s.composer.voice.dictation_seconds.saturating_add((token.snapshot().frames as u64)*80/1000);
                if let Some(v) = s
                    .composer
                    .voice
                    .live
                    .as_mut()
                    .filter(|v| VoiceArc::ptr_eq(&v.control, &token))
                {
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
        if self.composer.voice.call.is_some() || self.composer.voice.live.is_some()
            || !self.voice_target().is_some_and(|(i, _)| i == *input)
        {
            return None;
        }
        let target = input.clone();
        Some(
            Button::new("voice.live.start")
                .ghost()
                .icon(ShellIcon::Mic)
                .accessibility_label("Dictate with Muse Voice")
                .tooltip("Dictate · Alt+V · Uses voice API credits")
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
        let status = match &v.result {
            Some(Ok(_)) => "Review dictation",
            Some(Err(_)) => "Muse Voice",
            None if finished => "Finishing…",
            None if paused => "Paused",
            None if frame.listening => "Listening",
            None => "Connecting…",
        };
        let accent = cx.theme().primary;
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
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .h(px(26.))
                        .opacity(if paused { 0.4 } else { 1. })
                        .children(frame.levels.into_iter().map(|n| {
                            div()
                                .rounded_full()
                                .w(px(3.))
                                .h(px(3. + n as f32 * 0.22))
                                .bg(accent)
                        })),
                )
                .child(div().flex_1())
                .child(
                    Button::new("voice.pause")
                        .ghost()
                        .label(if paused { "Resume" } else { "Pause" })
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
                        .primary()
                        .label("Stop")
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
            row = row.child(div().flex_1()).child(
                Button::new("voice.insert")
                    .primary()
                    .label("Insert")
                    .on_activate(
                        words.trim().is_empty(),
                        cx.listener(move |s, _, w, cx| {
                            s.reconcile_live_voice();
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
                .ghost()
                .label(if v.result.is_some() {
                    "Dismiss"
                } else {
                    "Cancel"
                })
                .on_activate(
                    false,
                    cx.listener(move |s, _, _, cx| {
                        if s.composer
                            .voice
                            .live
                            .as_ref()
                            .is_some_and(|v| VoiceArc::ptr_eq(&v.control, &discard))
                        {
                            s.composer.voice.live = None;
                            cx.notify();
                        }
                    }),
                ),
        );
        let words = match &v.result {
            Some(Ok(text)) => text.clone(),
            Some(Err(e)) => e.to_string(),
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
                .rounded_lg()
                .border_1()
                .border_color(cx.theme().border)
                .p_3()
                .gap_2()
                .child(row)
                .when(frame.frames>0,|g|g.child(div().text_sm().text_color(cx.theme().muted_foreground)
                    .child(format!("Voice API · ≈ ${:.4} · $0.18 per audio hour",frame.frames as f64*0.08*0.18/3600.))))
                .child(
                    div()
                        .id("voice.transcript")
                        .max_h(px(132.))
                        .overflow_y_scroll()
                        .text_sm()
                        .child(words),
                )
                .when(!v.warning.is_empty(), |g| g.child(v.warning))
                .into_any_element(),
        )
    }
}
