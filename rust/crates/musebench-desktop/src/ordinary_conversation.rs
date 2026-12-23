use musebench_platform::ordinary_profile::{
    CallSettings, RealtimeCall, headset_outputs, headset_test,
};
struct CallPane {
    owner: Option<Selection>,
    input: Entity<TextareaState>,
    revision: u64,
    config: CallSettings,
    outputs: Vec<(u32, String)>,
    headphones: bool,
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
    pub(in crate::ordinary_startup_view) fn voice_estimate_seconds(&self)->(u64,u64) {
        (self.composer.voice.call_seconds,self.composer.voice.dictation_seconds)
    }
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
        if call.running || call.ended || !call.headphones || !w.is_window_active() {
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
                s.composer.voice.call_seconds = s
                    .composer
                    .voice
                    .call_seconds
                    .saturating_add(control.seconds.load(Order::Acquire));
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
                .label("Voice chat")
                .tooltip("Start a separate Muse Voice call")
                .on_activate(
                    locked,
                    cx.listener(move |s, _, _, cx| {
                        let Some((input, revision)) = s.voice_target() else {
                            return;
                        };
                        if input != target
                            || s.composer.voice.live.is_some()
                            || s.composer.voice.call.is_some()
                        {
                            return;
                        }
                        let outputs = headset_outputs();
                        s.composer.voice.call = Some(CallPane {
                            input,
                            revision,
                            owner: s.selected.clone(),
                            config: CallSettings {
                                minutes: 5,
                                idle: 60,
                                voice: "jade",
                                language: "English",
                                output: outputs[0].0,
                            },
                            outputs,
                            headphones: false,
                            control: Default::default(),
                            running: false,
                            ended: false,
                            retain: false,
                            notice: String::new(),
                        });
                        cx.notify();
                    }),
                ),
        )
    }
    fn call_panel(&self, p: &CallPane, cx: &mut Context<Self>) -> AnyElement {
        let cfg = p.config;
        let (phase, words) = p.control.snapshot();
        let seconds = p.control.seconds.load(Order::Acquire);
        let muted = p.control.muted.load(Order::Acquire);
        let state = if p.running {
            if phase.is_empty() {
                "Connecting…"
            } else {
                phase
            }
        } else if p.ended {
            "Ended"
        } else {
            "Headset setup"
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded_lg()
            .bg(cx.theme().muted)
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "Muse Voice   ·   {state}   {:02}:{:02}",
                seconds / 60,
                seconds % 60
            )))
            .child(div().text_sm().child(format!(
                "Voice API key · 2¢/min including silence · {}¢ maximum estimate · {}s idle limit",
                cfg.minutes * 2,
                cfg.idle
            )));
        let mut buttons = div().flex().items_center().flex_wrap().gap_2();
        if !p.running && !p.ended {
            body=body.child("Conversation only. No tools or approvals. Leaving the chat or switching apps ends the call.");
            for (idx, label) in [
                format!("Voice · {}", cfg.voice),
                cfg.language.into(),
                format!("{} min", cfg.minutes),
                format!("Idle {}s", cfg.idle),
                p.outputs
                    .iter()
                    .find(|o| o.0 == cfg.output)
                    .unwrap()
                    .1
                    .clone(),
                if p.headphones {
                    "✓ Headphones on"
                } else {
                    "Confirm headphones"
                }
                .to_owned(),
                if p.retain {
                    "Keep for copying"
                } else {
                    "Discard transcript"
                }
                .to_owned(),
            ]
            .into_iter()
            .enumerate()
            {
                buttons =
                    buttons.child(Button::new(("voice.option", idx)).label(label).on_activate(
                        false,
                        cx.listener(move |v, _, _, cx| {
                            let Some(p) = v
                                .composer
                                .voice
                                .call
                                .as_mut()
                                .filter(|x| !x.running && !x.ended)
                            else {
                                return;
                            };
                            let c = &mut p.config;
                            match idx {
                                0 => c.voice = if c.voice == "jade" { "rain" } else { "jade" },
                                1 => {
                                    let langs = [
                                        "English",
                                        "French",
                                        "German",
                                        "Spanish",
                                        "Portuguese",
                                        "Italian",
                                        "Mandarin",
                                        "Japanese",
                                        "Korean",
                                        "Hindi",
                                        "Malay",
                                    ];
                                    c.language = langs[(langs
                                        .iter()
                                        .position(|l| *l == c.language)
                                        .unwrap_or(0)
                                        + 1)
                                        % langs.len()];
                                }
                                2 => {
                                    c.minutes = match c.minutes {
                                        1 => 5,
                                        5 => 10,
                                        _ => 1,
                                    }
                                }
                                3 => {
                                    c.idle = match c.idle {
                                        30 => 60,
                                        60 => 120,
                                        _ => 30,
                                    }
                                }
                                4 => {
                                    let i =
                                        p.outputs.iter().position(|o| o.0 == c.output).unwrap_or(0);
                                    c.output = p.outputs[(i + 1) % p.outputs.len()].0;
                                    p.headphones = false;
                                }
                                5 => p.headphones = !p.headphones,
                                _ => p.retain = !p.retain,
                            }
                            cx.notify();
                        }),
                    ));
            }
            let token = p.control.clone();
            buttons = buttons
                .child(
                    Button::new("voice.headset")
                        .label("Play test tone")
                        .on_activate(
                            false,
                            cx.listener(move |_, _, w, cx| {
                                let token = token.clone();
                                let job = cx
                                    .background_executor()
                                    .spawn(async move { headset_test(cfg.output) });
                                cx.spawn_in(w, async move |this, cx| {
                                    let result = job.await;
                                    let _ = this.update_in(cx, |s, _, cx| {
                                        if let Some(p) =
                                            s.composer.voice.call.as_mut().filter(|p| {
                                                VoiceArc::ptr_eq(&p.control, &token)
                                                    && !p.running
                                                    && p.config.output == cfg.output
                                            })
                                        {
                                            p.notice =
                                                result.err().unwrap_or("Test tone finished").into();
                                            cx.notify();
                                        }
                                    });
                                })
                                .detach();
                            }),
                        ),
                )
                .child(
                    Button::new("voice.connect")
                        .primary()
                        .label("Connect")
                        .on_activate(
                            !p.headphones,
                            cx.listener(|s, _, w, cx| s.start_conversation(w, cx)),
                        ),
                );
        } else if p.running {
            if seconds * 5 >= cfg.minutes * 60 * 4 {
                body = body.child("80% of your call limit reached.");
            }
            let control = p.control.clone();
            buttons = buttons.child(
                Button::new("voice.mute")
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
            Button::new("voice.exit")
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
            .child(p.notice.clone())
            .into_any_element()
    }
}
