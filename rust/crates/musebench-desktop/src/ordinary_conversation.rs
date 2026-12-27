use musebench_platform::ordinary_profile::{
    CallSettings, RealtimeCall, VoiceCallPreferences, headset_outputs, headset_test,
};
struct CallPane {
    agent_attempt:Option<u64>,
    next_request: Option<String>,
    awaiting:bool,
    command: Option<String>,
    owner: Option<Selection>,
    input: Entity<TextareaState>,
    revision: u64,
    config: CallSettings,
    control: VoiceArc<RealtimeCall>,
    running: bool,
    ended: bool,
    retain: bool,
    notice: String,
    reveal: VoiceReveal,
}
impl Drop for CallPane {
    fn drop(&mut self) {
        self.control.cancel.store(true, Order::Release);
    }
}
impl OrdinaryStartupView {
    fn start_conversation(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        self.reconcile_live_voice(w, cx);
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
        call.control.agent.store(call.agent_attempt.is_some(),Order::Release);
        call.notice.clear();
        call.control.retain.store(call.retain, Order::Release);
        let cfg = call.config;
        let control = call.control.clone();
        let worker = control.clone();
        let ticker = control.clone();
        let profile = self.saved.profile.clone();
        #[cfg(all(test, feature = "standalone", debug_assertions))]
        let probe = self.composer.voice.probe_audio.clone();
        let job = cx.background_executor().spawn(async move {
            #[cfg(all(test, feature = "standalone", debug_assertions))]
            if let Some(wav) = probe {
                return profile.private_call_wav(cfg, &worker, &wav);
            }
            profile.realtime_call(hwnd, cfg, &worker)
        });
        cx.spawn_in(w, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                if !this
                    .update_in(cx, |s, w, cx| {
                        let current =
                            s.composer.voice.call.as_ref().is_some_and(|p| {
                                p.running && VoiceArc::ptr_eq(&ticker, &p.control)
                            });
                        if current {
                            let call = s.composer.voice.call.as_mut().unwrap();
                            let rolling = ticker.partial();
                            call.reveal.advance(&rolling, !cx.theme().motion.duration_normal.is_zero());
                            #[cfg(feature="standalone")]
                            s.poll_spoken_turn(&ticker,w,cx);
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
                    p.reveal.visible.clear();
                    if result.is_ok() && (!p.retain || p.control.snapshot().1.is_empty()) {
                        s.composer.voice.call = None;
                        cx.notify();
                        return;
                    }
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
            || !self.show_voice_control(input, locked)
        {
            return None;
        }
        let target = input.clone();
        let linked=self.agent_call_target().is_some();
        // Keep the inverse surface behind the waveform throughout pointer interaction.
        let surface = cx.theme().foreground;
        let ink = cx.theme().background;
        let voice_style = gpui_kit::component::button::ButtonCustomVariant::new(cx)
            .color(surface)
            .foreground(ink)
            .hover(surface.opacity(0.92))
            .active(surface.opacity(0.82));
        Some(
            Button::new("voice.conversation")
                .custom(voice_style)
                // GPUI blends custom fills toward transparent in the idle state.
                .bg(surface)
                .w(px(36.)).h(px(36.)).p_0().rounded_full()
                .accessibility_label("Start voice chat")
                .child(div().flex().items_center().gap(px(2.)).children(
                    [6., 13., 18., 10., 6.].into_iter().map(|height|
                        div().w(px(2.)).h(px(height)).rounded_full().bg(ink)
                    )
                ))
                .tooltip(if linked {"Talk to this agent · Sends spoken turns and reads replies"} else if self.saved.profile.hosted_voice_available() {"Start Muse Voice"} else {"Start Muse Voice · Voice API, 2¢/min"})
                .on_activate(
                    locked,
                    cx.listener(move |s, _, w, cx| {
                        s.begin_voice_call(&target, linked, w,cx);
                    }),
                ),
        )
    }
    fn begin_voice_call(&mut self,target:&Entity<TextareaState>,linked:bool,w:&mut Window,cx:&mut Context<Self>){
        let s=self;
        let Some((input, revision)) = s.voice_target() else {
            return;
        };
        if input != *target
            || s.composer.voice.live.is_some()
            || s.composer.voice.call.is_some()
        {
            return;
        }
        if !w.is_window_active() || s.room_visible() { return; }
        if s.voice_setup_needed(&input,revision,Some(linked),cx){return;}
        let mut prefs = s.appearance.review.as_ref()
            .map(|r| r.value.voice_call.clone()).unwrap_or_default();
        prefs.headphones |= s.composer.voice.headset_ok;
        let outputs = headset_outputs();
        let config = call_config(&prefs, &outputs);
        let issue = match s.saved.profile.effective_voice_budget_status() {
                Err(e) => Some(e),
                Ok(b) => call_setup_issue(&prefs, config.as_ref(), b.committed_dollars + if linked { config.as_ref().map_or(0., |v|v.minutes as f64 * 0.003) }else{0.}, b.cap_dollars),
            };
        if let Some(message) = issue {
            s.voice_inline_error(&input,revision,Some(linked),message);
            cx.notify();
            return;
        }
        let Some(config) = config else { return };
        let agent_attempt=s.agent_call_target();
        if linked!=agent_attempt.is_some(){return;}
        #[cfg(feature="standalone")]
        if linked && !s.agent_editor_empty(w,cx){
            s.spoken_draft_notice();
            cx.notify();return;
        }
        s.composer.voice.suggestion=None;
        s.composer.voice.call = Some(CallPane {
            agent_attempt,next_request:None,awaiting:false,command:None,
            input,
            revision,
            owner: s.selected.clone(),
            config,
            control: Default::default(),
            running: false,
            ended: false,
            retain: prefs.retain,
            notice: String::new(),
            reveal: VoiceReveal::default(),
        });
        s.start_conversation(w, cx);
    }
    fn call_panel(&self, p: &CallPane, cx: &mut Context<Self>) -> AnyElement {
        let seconds = p.control.seconds.load(Order::Acquire);
        let time = format!("{}:{:02}", seconds / 60, seconds % 60);
        if p.running {
            let muted = p.control.muted.load(Order::Acquire);
            let control = p.control.clone();
            let label = if muted { "Unmute microphone" } else { "Mute microphone" };
            let near_cap = seconds * 5 >= p.config.minutes * 60 * 4;
            let warning = if near_cap { " · 80% of call limit reached" } else { "" };
            let toggle = Button::new("voice.mute").ghost().compact().rounded_full()
                .icon(if muted { ShellIcon::Play } else { ShellIcon::Pause })
                .label(time).accessibility_label(label).tooltip(format!("{label}{warning}"))
                .selected(muted)
                .when(near_cap, |button| button.text_color(rgb(0xe6a23a)))
                .on_activate(control.cancel.load(Order::Acquire), cx.listener(move |_, _, _, cx| {
                    control.muted.store(!muted, Order::Release);
                    cx.notify();
                }));
            return div().w_full().min_w_0().flex().items_center().gap_2()
                .child(toggle).child(voice_waveform(p.control.waveform(), muted, cx))
                .into_any_element();
        }
        let (_, words) = p.control.snapshot();
        let mut buttons = div().flex().items_center().flex_wrap().gap_2().py_1()
            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(time))
            .child(div().flex_1());
        if p.ended && p.retain && !words.is_empty() {
            if let Some(request) = p.control.last_request().filter(|_|p.agent_attempt.is_none()) {
                let token = p.control.clone();
                buttons = buttons.child(Button::new("voice.review.request")
                    .label("Review last request in draft")
                    .on_activate(false, cx.listener(move |s, _, w, cx| {
                        s.reconcile_live_voice(w, cx);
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
        let token = p.control.clone();
        buttons = buttons.child(
            Button::new("voice.exit").ghost().rounded_full().icon(ShellIcon::X)
                .accessibility_label("Dismiss voice chat").tooltip("Dismiss")
                .on_activate(false, cx.listener(move |s, _, _, cx| {
                    if s.composer.voice.call.as_ref().is_some_and(|p|
                        !p.running && VoiceArc::ptr_eq(&p.control, &token)) {
                        s.composer.voice.call = None;
                        cx.notify();
                    }
                })),
        );
        div().flex().flex_col().gap_1().child(buttons)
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
        let hosted = self.hosted_voice_selected();
        let mut group = div().flex().flex_col().gap_2().py_3().border_t_1().border_color(cx.theme().border)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Voice calls"))
            .child(div().text_sm().text_color(muted).child(if hosted {"Use headphones to prevent echo. Switching apps ends the call."} else {"The waveform starts a paid call. Use headphones to prevent echo. Switching apps ends the call."}));
        #[cfg(feature="standalone")]
        {
            let linked=self.composer.voice.agent_calls;
            group=group.child(div().flex().items_center().gap_2()
                .child(div().flex_1().child("Talk to the connected agent").child(div().text_sm().text_color(muted)
                .child("Send finished speech to this Code chat and read replies via Meta. Current permissions apply.")))
                .child(voice_switch("voice.link.agent","Talk to the connected agent",linked,cx).on_activate(locked,cx.listener(move|v,_,_,cx|{
                    v.composer.voice.agent_calls=!linked;cx.notify();
                }))));
        }
        let minutes = DURATIONS.get(p.duration).copied().unwrap_or(5);
        for (i, (name, value)) in [
            ("Voice", if p.rain { "Rain" } else { "Jade" }.to_owned()),
            ("Language", LANGUAGES.get(p.language).unwrap_or(&"English").to_string()),
            ("Call limit", if hosted { format!("{minutes} min") } else { format!("{minutes} min · ≈ {:.1}¢", minutes as f64 * if self.composer.voice.agent_calls {2.3} else {2.}) }),
            ("End after silence", format!("{}s", IDLE.get(p.idle).unwrap_or(&60))),
            ("Output", if p.output.is_empty() { "Windows default".to_owned() } else { p.output.clone() }),
            ("Use headphones", if p.headphones { "Confirmed" } else { "Confirm" }.to_owned()),
            ("Keep transcript until closed", if p.retain { "On" } else { "Off" }.to_owned()),
        ].into_iter().enumerate() {
            let review = review.clone();
            let devices = devices.clone();
            let mut row = div().flex().items_center().min_h(px(36.)).gap_2().flex_wrap().child(div().min_w(px(132.)).flex_1().child(name));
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
                    if matches!(i,4|5){v.composer.voice.headset_ok=false;}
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

impl OrdinaryStartupView {
    fn agent_call_target(&self)->Option<u64>{
        #[cfg(feature="standalone")]
        if self.composer.voice.agent_calls && self.connected_voice_target().is_some(){return self.spoken_connection();}
        None
    }
    fn call_target_valid(&self,p:&CallPane)->bool{
        #[cfg(feature="standalone")]
        if let Some(attempt)=p.agent_attempt{
            return !self.opening && !self.closing && self.section==Section::Code && self.spoken_connection()==Some(attempt)
                && self.local_cli.connected_muse() && !self.has_full_view() && self.document_viewer.is_none();
        }
        self.voice_target()==Some((p.input.clone(),p.revision))
    }
    #[cfg(feature="standalone")]
    pub(in crate::ordinary_startup_view) fn agent_panel(&self,cx:&mut Context<Self>)->Option<AnyElement>{
        let call=self.composer.voice.call.as_ref().filter(|p|p.agent_attempt.is_some())?;
        if !call.running { return Some(self.call_panel(call,cx)); }
        Some(div().flex().flex_col().gap_2().w_full().min_w_0()
            .child(self.voice_caption(call, cx))
            .child(self.call_panel(call, cx))
            .child(div().flex().items_center().justify_end().children(self.active_mic(&call.input, cx)))
            .into_any_element())
    }
    #[cfg(feature="standalone")]
    fn poll_spoken_turn(&mut self,c:&VoiceArc<RealtimeCall>,w:&mut Window,cx:&mut Context<Self>){
        if !c.agent.load(Order::Acquire)||c.cancel.load(Order::Acquire){return;}
        self.reconcile_live_voice(w, cx);
        let Some(p)=self.composer.voice.call.as_ref() else{return};
        if !w.is_window_active()||self.spoken_connection().is_none(){
            c.cancel.store(true,Order::Release);return;
        }
        let (busy,pending,editor)=self.spoken_editor_state();
        if busy || !p.running || p.ended{return;}
        if let Some(words)=p.next_request.as_ref(){
            if !self.spoken_review_matches(words,w,cx){c.cancel.store(true,Order::Release);return;}
            let p=self.composer.voice.call.as_mut().unwrap();
            p.next_request=None;p.awaiting=true;
            self.send_spoken_review(w,cx);
            return;
        }
        if p.awaiting{
            if !pending{c.cancel.store(true,Order::Release);}
            return;
        }
        if !editor{
            if !pending{self.reopen_spoken_editor(w,cx);}
            return;
        }
        if let Some(words)=c.take_agent_turn(){
            if !self.agent_editor_empty(w,cx)||words.starts_with('/')||c.muted.load(Order::Acquire){
                c.cancel.store(true,Order::Release);return;
            }
            self.composer.voice.call.as_mut().unwrap().next_request=Some(words.clone());
            self.prepare_spoken_request(words,w,cx);
        }
    }
    #[cfg(feature="standalone")]
    pub(in crate::ordinary_startup_view) fn bind_spoken_command(&mut self,attempt:u64,id:&str){
        if let Some(p)=self.composer.voice.call.as_mut().filter(|p|p.agent_attempt==Some(attempt)&&p.awaiting&&p.command.is_none()){
            p.command=Some(id.to_owned());
        }
    }
    #[cfg(feature="standalone")]
    pub(in crate::ordinary_startup_view) fn finish_spoken_command(&mut self,attempt:u64,id:&str,text:&str){
        if let Some(p)=self.composer.voice.call.as_mut().filter(|p|p.agent_attempt==Some(attempt)&&p.command.as_deref()==Some(id)&&p.owner==self.selected){
            p.command=None;
            p.awaiting=false;
            p.control.agent_answer(text);
        }
    }
}
