use musebench_platform::ordinary_profile::{
    CallSettings, RealtimeCall, VoiceCallPreferences, headset_outputs, headset_test,
};
struct CallPane {
    owner: Option<Selection>,
    input: Entity<TextareaState>,
    revision: u64,
    config: CallSettings,
    control: VoiceArc<RealtimeCall>,
    running: bool,
    ended: bool,
    retain: bool,
    notice: String,
}
impl Drop for CallPane {
    fn drop(&mut self) {
        self.control.cancel.store(true, Order::Release);
    }
}
impl OrdinaryStartupView {
    fn start_conversation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        self.reconcile_live_voice();
        let Ok(RawWindowHandle::Win32(native)) = w.window_handle().map(|h| h.as_raw()) else {
            return;
        };
        let hwnd = native.hwnd.get();
        let Some(call) = self.composer.voice.call.as_mut() else {
            return;
        };
        if call.running || call.ended || !w.is_window_active() {
            return;
        }
        call.running = true;
        call.notice.clear();
        call.control.retain.store(call.retain, Order::Release);
        let cfg = call.config;
        let control = call.control.clone();
        let worker = control.clone();
        let ticker = control.clone();
        let profile = self.saved.profile.clone();
        let job = cx
            .background_executor()
            .spawn(async move { profile.realtime_call(hwnd, cfg, &worker) });
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(200))
                    .await;
                if !this
                    .update_in(cx, |s, _, cx| {
                        let current =
                            s.composer.voice.call.as_ref().is_some_and(|p| {
                                p.running && VoiceArc::ptr_eq(&ticker, &p.control)
                            });
                        if current {
                            cx.notify();
                        }
                        current
                    })
                    .unwrap_or(false)
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |s, _, cx| {
                if let Some(p) = s
                    .composer
                    .voice
                    .call
                    .as_mut()
                    .filter(|p| VoiceArc::ptr_eq(&control, &p.control))
                {
                    p.running = false;
                    p.ended = true;
                    p.notice = match result {
                        Ok(()) => "Call ended".into(),
                        Err(e) => format!("Disconnected · {e}"),
                    };
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }
    pub(in crate::ordinary_startup_view) fn conversation_button(
        &self,
        input: &Entity<TextareaState>,
        locked: bool,
        cx: &mut Context<Self>,
    ) -> Option<Button> {
        if self.composer.voice.live.is_some()
            || self.composer.voice.call.is_some()
            || !self.voice_target().is_some_and(|(i, _)| i == *input)
        {
            return None;
        }
        let target = input.clone();
        Some(
            Button::new("voice.conversation")
                .ghost()
                .w(px(32.)).h(px(32.)).px(px(0.)).rounded_full()
                .bg(cx.theme().muted)
                .accessibility_label("Start voice chat")
                .child(div().flex().items_center().gap(px(2.)).children(
                    [6., 13., 18., 10., 6.].into_iter().map(|height|
                        div().w(px(2.)).h(px(height)).rounded_full().bg(cx.theme().foreground)
                    )
                ))
                .tooltip("Start Muse Voice · Voice API, 2¢/min")
                .on_activate(
                    locked,
                    cx.listener(move |s, _, w, cx| {
                        let Some((input, revision)) = s.voice_target() else {
                            return;
                        };
                        if input != target
                            || s.composer.voice.live.is_some()
                            || s.composer.voice.call.is_some()
                        {
                            return;
                        }
                        if !w.is_window_active() || s.room_visible() { return; }
                        let prefs = s.appearance.review.as_ref()
                            .map(|r| r.value.voice_call.clone()).unwrap_or_default();
                        let outputs = headset_outputs();
                        let config = call_config(&prefs, &outputs);
                        let issue = if s.saved.profile.voice_keywords().is_err() {
                            Some("Add your Voice API key to start calls.")
                        } else {
                            match s.saved.profile.voice_budget_status() {
                                Err(e) => Some(e),
                                Ok(b) => call_setup_issue(&prefs, config.as_ref(), b.committed_dollars, b.cap_dollars),
                            }
                        };
                        if let Some(message) = issue {
                            if s.select_settings_category("voice", w, cx) {
                                s.composer.voice.setup_notice = message.into();
                            }
                            cx.notify();
                            return;
                        }
                        let Some(config) = config else { return };
                        s.composer.voice.call = Some(CallPane {
                            input,
                            revision,
                            owner: s.selected.clone(),
                            config,
                            control: Default::default(),
                            running: false,
                            ended: false,
                            retain: prefs.retain,
                            notice: String::new(),
                        });
                        s.start_conversation(w, cx);
                    }),
                ),
        )
    }
    fn call_panel(&self, p: &CallPane, cx: &mut Context<Self>) -> AnyElement {
        let cfg = p.config;
        let (phase, words) = p.control.snapshot();
        let seconds = p.control.seconds.load(Order::Acquire);
        let muted = p.control.muted.load(Order::Acquire);
        let state = if !p.running { "Ended" } else if muted { "Muted" }
            else if phase.is_empty() { "Connecting…" } else { phase };
        let mut body = div().flex().flex_col().gap_1();
        let mut buttons = div().flex().items_center().flex_wrap().gap_2().py_1()
            .child(div().size(px(8.)).rounded_full().bg(if muted || !p.running {
                cx.theme().muted_foreground
            } else { cx.theme().primary }))
            .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(state))
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child(format!("{:02}:{:02}", seconds / 60, seconds % 60)))
            .child(div().flex_1());
        if p.running {
            if seconds * 5 >= cfg.minutes * 60 * 4 {
                body = body.child("80% of your call limit reached.");
            }
            let control = p.control.clone();
            buttons = buttons.child(
                Button::new("voice.mute").ghost().rounded_full()
                    .label(if muted { "Unmute" } else { "Mute" })
                    .on_activate(
                        false,
                        cx.listener(move |_, _, _, cx| {
                            control.muted.store(!muted, Order::Release);
                            cx.notify();
                        }),
                    ),
            );
        }
        if p.ended && p.retain && !words.is_empty() {
            if let Some(request) = p.control.last_request() {
                let token = p.control.clone();
                buttons = buttons.child(Button::new("voice.review.request")
                    .label("Review last request in draft")
                    .on_activate(false, cx.listener(move |s, _, w, cx| {
                        s.reconcile_live_voice();
                        let max = if s.session_browser_open() { 4000 } else { 16000 };
                        let Some(call) = s.composer.voice.call.as_mut().filter(|v|
                            v.ended && v.retain && VoiceArc::ptr_eq(&v.control, &token)
                        ) else { return; };
                        let input = call.input.clone();
                        if input.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) {
                            call.notice = "Finish typing before inserting.".into();
                            cx.notify();
                            return;
                        }
                        let mut text = input.read(cx).value().to_string();
                        if !text.is_empty() { text.push_str("\n\n"); }
                        text.push_str(&request);
                        if text.encode_utf16().count() > max {
                            call.notice = "Shorten the draft before inserting.".into();
                        } else {
                            s.composer.voice.call = None;
                            input.update(cx, |i, cx| i.set_value(text, w, cx));
                            input.read(cx).focus_handle(cx).focus(w, cx);
                        }
                        cx.notify();
                    })));
            }
            buttons = buttons.child(
                Button::new("voice.copy.transcript")
                    .label("Copy transcript")
                    .on_activate(
                        false,
                        cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(words.clone()))
                        }),
                    ),
            );
        }
        buttons = buttons.child(
            Button::new("voice.exit").rounded_full()
                .label(if p.running { "End call" } else { "Close" })
                .on_activate(
                    false,
                    cx.listener(|s, _, _, cx| {
                        if let Some(p) = s.composer.voice.call.as_mut() {
                            if p.running {
                                p.control.cancel.store(true, Order::Release);
                            } else {
                                s.composer.voice.call = None;
                            }
                        }
                        cx.notify();
                    }),
                ),
        );
        body.child(buttons)
            .when(!p.notice.is_empty() && p.notice != "Call ended", |row| row.child(div().text_sm().child(p.notice.clone())))
            .into_any_element()
    }
}

const LANGUAGES: [&str; 11] = ["English", "French", "German", "Spanish", "Portuguese", "Italian", "Mandarin", "Japanese", "Korean", "Hindi", "Malay"];
const DURATIONS: [u64; 3] = [5, 10, 1];
const IDLE: [u64; 3] = [60, 120, 30];

fn call_config(p: &VoiceCallPreferences, devices: &[(u32, String)]) -> Option<CallSettings> {
    let device = if p.output.is_empty() { devices.first() } else {
        devices.iter().skip(1).find(|(_, name)| name == &p.output)
    }?;
    Some(CallSettings {
        voice: if p.rain { "rain" } else { "jade" },
        minutes: *DURATIONS.get(p.duration)?,
        idle: *IDLE.get(p.idle)?,
        language: LANGUAGES.get(p.language)?,
        output: device.0,
    })
}

fn call_setup_issue(p: &VoiceCallPreferences, cfg: Option<&CallSettings>, used: f64, cap: u32) -> Option<&'static str> {
    let Some(cfg) = cfg else { return Some("Choose an available audio output.") };
    if cap == 0 { Some("Voice is paused. Choose a spending cap to enable calls.") }
    else if used + cfg.minutes as f64 * 0.02 > cap as f64 + 1e-9 { Some("Choose a shorter call or adjust the spending cap.") }
    else if !p.headphones { Some("Confirm your headphones to enable one-click calls.") }
    else { None }
}

impl OrdinaryStartupView {
    fn call_preferences(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let Some(review) = self.appearance.review.clone() else { return div() };
        let p = &review.value.voice_call;
        let devices = headset_outputs();
        let cfg = call_config(p, &devices);
        let locked = busy || self.appearance.writing || self.composer.voice.call.is_some();
        let muted = cx.theme().muted_foreground;
        let mut group = div().flex().flex_col().gap_2().py_3().border_t_1().border_color(cx.theme().border)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Voice calls"))
            .child(div().text_sm().text_color(muted).child("The waveform starts a paid call. Use headphones to prevent echo. Switching apps ends the call."));
        let minutes = DURATIONS.get(p.duration).copied().unwrap_or(5);
        for (i, (name, value)) in [
            ("Voice", if p.rain { "Rain" } else { "Jade" }.to_owned()),
            ("Language", LANGUAGES.get(p.language).unwrap_or(&"English").to_string()),
            ("Call limit", format!("{minutes} min · {}¢ max", minutes * 2)),
            ("End after silence", format!("{}s", IDLE.get(p.idle).unwrap_or(&60))),
            ("Output", if p.output.is_empty() { "Windows default".to_owned() } else { p.output.clone() }),
            ("Use headphones", if p.headphones { "Confirmed" } else { "Confirm" }.to_owned()),
            ("Keep transcript until closed", if p.retain { "On" } else { "Off" }.to_owned()),
        ].into_iter().enumerate() {
            let review = review.clone();
            let devices = devices.clone();
            let mut row = div().flex().items_center().gap_2().child(div().flex_1().child(name));
            if i == 4 {
                let output = cfg.as_ref().map(|c| c.output);
                row = row.child(Button::new("voice.headset").ghost().compact().label("Test")
                    .on_activate(locked || output.is_none(), cx.listener(move |_, _, w, cx| {
                        let Some(output) = output else { return };
                        let job = cx.background_executor().spawn(async move { headset_test(output) });
                        cx.spawn_in(w, async move |this, cx| {
                            let result = job.await;
                            let _ = this.update_in(cx, |s, _, cx| {
                                if s.selected_settings_category() == Some("voice") {
                                    s.composer.voice.setup_notice = result.err().unwrap_or("Test tone played.").into();
                                    cx.notify();
                                }
                            });
                        }).detach();
                    })));
            }
            group = group.child(row.child(Button::new(("voice.option", i)).compact()
                .accessibility_label(format!("{name} · {value}")).label(value)
                .on_activate(locked, cx.listener(move |v, _, w, cx| {
                    if v.selected_settings_category() != Some("voice") { return; }
                    let mut next = review.value.clone();
                    let p = &mut next.voice_call;
                    match i {
                        0 => p.rain = !p.rain,
                        1 => p.language = p.language.wrapping_add(1) % LANGUAGES.len(),
                        2 => p.duration = p.duration.wrapping_add(1) % DURATIONS.len(),
                        3 => p.idle = p.idle.wrapping_add(1) % IDLE.len(),
                        4 => {
                            let current = devices.iter().position(|o| o.1 == p.output).unwrap_or(0);
                            p.output = devices.get(current + 1).map(|d| d.1.clone()).unwrap_or_default();
                            p.headphones = false;
                        }
                        5 => p.headphones = !p.headphones,
                        _ => p.retain = !p.retain,
                    }
                    v.composer.voice.setup_notice.clear();
                    v.commit_appearance(review.clone(), next, "voiceCall", w, cx);
                }))));
        }
        group
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn voice_call_readiness_respects_budget_and_output() {
    let mut p = VoiceCallPreferences::default();
    let devices = [(u32::MAX, "Windows default".into()), (3, "Headset".into())];
    let cfg = call_config(&p, &devices).unwrap();
    assert!(call_setup_issue(&p, Some(&cfg), 0., 5).is_some());
    p.headphones = true;
    assert!(call_setup_issue(&p, Some(&cfg), 0., 0).is_some());
    assert!(call_setup_issue(&p, Some(&cfg), 4.91, 5).is_some());
    assert!(call_setup_issue(&p, Some(&cfg), 4.90, 5).is_none());
    p.output = "Headset".into();
    assert_eq!(call_config(&p, &devices).unwrap().output, 3);
    assert!(call_config(&p, &devices[..1]).is_none());
}
