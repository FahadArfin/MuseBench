pub(in crate::ordinary_startup_view) fn read_voice_key_file(file: &std::path::Path) -> Option<zeroize::Zeroizing<String>> {
    use std::io::Read;
    use std::path::{Component, Prefix};
    let Component::Prefix(prefix) = file.components().next()? else {
        return None;
    };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
        || !file.extension()?.eq_ignore_ascii_case("txt")
        || !file.symlink_metadata().ok()?.is_file()
    {
        return None;
    }
    let mut key = zeroize::Zeroizing::new(String::with_capacity(2060));
    std::fs::File::open(file)
        .ok()?
        .take(2060)
        .read_to_string(&mut key)
        .ok()?;
    (key.len() < 2060).then_some(key)
}

struct VoiceStart {
    input: Entity<TextareaState>,
    revision: u64,
    owner: Option<Selection>,
    call: Option<bool>,
    key: bool,
    cap: bool,
    headset: bool,
    suggested: Option<std::path::PathBuf>,
    show_setup: std::cell::Cell<bool>,
    reading: std::cell::Cell<bool>,
}

pub(in crate::ordinary_startup_view) fn suggested_key_path() -> Option<std::path::PathBuf> {
    let file = std::path::PathBuf::from(std::env::var_os("USERPROFILE")?)
        .join("Downloads")
        .join("meta api key.txt");
    file.symlink_metadata().ok()?.is_file().then_some(file)
}

impl OrdinaryStartupView {
    fn voice_start_current(&self, q: &VoiceStart) -> bool {
        self.selected == q.owner
            && self.voice_target() == Some((q.input.clone(), q.revision))
            && self.composer.voice.live.is_none()
            && self.composer.voice.call.is_none()
            && q.call.is_none_or(|linked| {
                !self.room_visible() && self.agent_call_target().is_some() == linked
            })
    }
    fn voice_inline_error(
        &mut self,
        input: &Entity<TextareaState>,
        revision: u64,
        call: Option<bool>,
        msg: &'static str,
    ) {
        self.composer.voice.quick = Some(std::rc::Rc::new(VoiceStart {
            owner: self.selected.clone(),
            input: input.clone(),
            revision,
            call,
            key: false,
            cap: false,
            headset: false,
            suggested: None,
            show_setup: std::cell::Cell::new(true),
            reading: Default::default(),
        }));
        self.composer.voice.quick_error = Some(msg);
    }
    fn voice_setup_needed(
        &mut self,
        input: &Entity<TextareaState>,
        revision: u64,
        call: Option<bool>,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.hosted_voice_pending() { return true; }
        self.composer.voice.quick = None;
        self.composer.voice.quick_error = None;
        let key = !self.saved.profile.voice_ready();
        let cap = match self.saved.profile.effective_voice_budget_status() {
            Ok(b) => b.cap_dollars == 0,
            Err(msg) => {
                self.voice_inline_error(input, revision, call, msg);
                cx.notify();
                return true;
            }
        };
        let headset = call.is_some()
            && !self.composer.voice.headset_ok
            && !self
                .appearance
                .review
                .as_ref()
                .is_some_and(|r| r.value.voice_call.headphones);
        if !key && !cap && !headset {
            return false;
        }
        self.composer.voice.quick = Some(std::rc::Rc::new(VoiceStart {
            owner: self.selected.clone(),
            input: input.clone(),
            revision,
            call,
            key,
            cap,
            headset,
            suggested: if key { suggested_key_path() } else { None },
            show_setup: std::cell::Cell::new(call.is_some() && !(key && self.saved.profile.hosted_voice_available())),
            reading: Default::default(),
        }));
        cx.notify();
        true
    }
    // Only one key source can claim a request, even on a second click
    // before the next frame. A dismissed or replaced request cannot record.
    fn begin_voice_key_read(&mut self, q: &std::rc::Rc<VoiceStart>, cx: &mut Context<Self>) -> bool {
        if self.busy() || !self.voice_start_current(q)
            || !self.composer.voice.quick.as_ref().is_some_and(|p| std::rc::Rc::ptr_eq(p, q))
            || q.reading.replace(true)
        {
            return false;
        }
        self.composer.voice.quick_error = None;
        cx.notify();
        true
    }
    fn complete_voice_start(
        &mut self,
        q: &std::rc::Rc<VoiceStart>,
        key: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        q.reading.set(false);
        cx.notify();
        if !self
            .composer
            .voice
            .quick
            .as_ref()
            .is_some_and(|p| std::rc::Rc::ptr_eq(p, q))
            || !self.voice_start_current(q)
            || self.busy()
        {
            return;
        }
        let ready = (|| -> Result<(), &'static str> {
            if q.key && self.saved.profile.voice_keywords().is_err() {
                let key = key.unwrap_or("").trim_start_matches('\u{feff}').trim();
                if !key.starts_with("LLM_") {
                    return Err("Choose a .txt file containing only your Meta API key.");
                }
                self.saved.profile.save_voice_key(key, "")?;
                self.composer.voice.autocomplete = false;
                self.composer.voice.suggestion = None;
            }
            if q.cap && self.saved.profile.voice_budget_status()?.cap_dollars == 0 {
                self.saved.profile.set_voice_budget_cap(5)?;
            }
            Ok(())
        })();
        if let Err(message) = ready {
            self.composer.voice.quick_error = Some(message);
            return;
        }
        if q.headset {
            self.composer.voice.headset_ok = true;
            // An appearance write makes the composer temporarily unavailable.
            // Resume only the original request, after the write has settled.
            if let Some(review) = self.appearance.review.clone() {
                let mut next = review.value.clone();
                next.voice_call.headphones = true;
                self.commit_appearance(review, next, "voiceCall", w, cx);
                if self.appearance.writing {
                    self.composer.voice.awaiting_headset = Some(std::rc::Rc::downgrade(q));
                    return;
                }
            }
        }
        self.resume_voice_start(q, w, cx);
    }
    pub(in crate::ordinary_startup_view) fn voice_preferences_finished(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(q) = self
            .composer
            .voice
            .awaiting_headset
            .take()
            .and_then(|weak| weak.upgrade())
        else {
            return;
        };
        if self
            .composer
            .voice
            .quick
            .as_ref()
            .is_some_and(|p| std::rc::Rc::ptr_eq(p, &q))
        {
            self.resume_voice_start(&q, w, cx);
        }
    }
    fn resume_voice_start(&mut self, q: &VoiceStart, w: &mut Window, cx: &mut Context<Self>) {
        if !self.voice_start_current(q) {
            return;
        }
        cx.notify();
        self.composer.voice.quick = None;
        if !w.is_window_active() {
            return;
        }
        if let Some(linked) = q.call {
            self.begin_voice_call(&q.input, linked, w, cx);
        } else {
            self.live_voice_shortcut(w, cx);
        }
    }
    fn voice_start_panel(&self, q: &std::rc::Rc<VoiceStart>, cx: &mut Context<Self>) -> AnyElement {
        let mut panel = div()
            .w_full()
            .min_w_0()
            .rounded(px(16.))
            .bg(cx.theme().primary.opacity(0.07))
            .border_1()
            .border_color(cx.theme().primary.opacity(0.18))
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .text_sm();
        let mut actions = div().flex().items_center().flex_wrap().gap_2();
        if q.key && !q.show_setup.get() && self.saved.profile.hosted_voice_available() {
            let pending = q.clone();
            return div().w_full().flex().flex_col().gap_1()
                .child(self.hosted_voice_panel(false, false, cx))
                .when(!self.hosted_voice_pending(), |group| group.child(
                    div().flex().justify_end().items_center().gap_1()
                        .child(Button::new("voice.personal").ghost().rounded_full().compact()
                            .label("Use my own key")
                            .on_activate(false, cx.listener(move |_,_,_,cx| {
                                pending.show_setup.set(true);
                                cx.notify();
                            })))
                        .child(Button::new("voice.dismiss.hosted").ghost().rounded_full().compact()
                            .icon(ShellIcon::X).accessibility_label("Dismiss voice sign-in")
                            .on_activate(false, cx.listener(|s,_,_,cx| {
                                s.cancel_voice_login();
                                s.composer.voice.quick = None;
                                cx.notify();
                            })))
                )).into_any_element();
        }
        if !q.show_setup.get() {
            let pending = q.clone();
            return div().flex().items_center().justify_end().gap_1()
                .child(Button::new("dictation.setup").rounded_full().icon(ShellIcon::Settings)
                    .tooltip("Set up dictation · Meta API credits")
                    .accessibility_label("Set up dictation with Meta API credits")
                    .on_activate(false, cx.listener(move |_,_,_,cx| {
                        pending.show_setup.set(true);
                        cx.notify();
                    })))
                .child(Button::new("dictation.dismiss").ghost().rounded_full().icon(ShellIcon::X)
                    .tooltip("Cancel").accessibility_label("Cancel dictation setup")
                    .on_activate(false, cx.listener(|s,_,_,cx| {
                        s.composer.voice.quick = None;
                        cx.notify();
                    }))).into_any_element();
        }
        let reading = q.reading.get();
        let title = match q.call {
            Some(true) => "Talk to this agent",
            Some(false) => "Voice chat",
            None => "Dictation",
        };
        panel = panel.child(div().flex().items_center().gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .when(reading, |row| row.child(div().id("voice.key.reading").role(Role::Status)
                .text_sm().text_color(cx.theme().muted_foreground).child("Reading key…")))
            .child(div().flex_1())
            .child(Button::new("voice.quick.dismiss")
                .ghost().compact().rounded_full().icon(ShellIcon::X)
                .accessibility_label("Dismiss voice setup").tooltip("Dismiss · Esc")
                .on_activate(false, cx.listener(|s, _, _, cx| {
                    s.cancel_voice_login();
                    s.composer.voice.quick = None;
                    s.composer.voice.quick_error = None;
                    cx.notify();
                }))));
        let mut info = vec![];
        if q.key {
            info.push("Save key in Windows Credential Manager");
        }
        if q.cap {
            info.push("$5 voice cap");
        }
        if q.headset {
            info.push("Confirm headphones are on");
        }
        if !info.is_empty() && !self.hosted_voice_selected() {
            info.push("Meta API credits");
        }
        if !info.is_empty() {
            panel = panel.child(div().text_sm().text_color(cx.theme().muted_foreground).child(info.join(" · ")));
        }
        if let Some(msg) = self.composer.voice.quick_error {
            panel = panel.child(div().id("voice.quick.error").role(Role::Status).child(msg));
        }
        if q.key {
            let pending = q.clone();
            if let Some(name) = ["MODEL_API_KEY", "META_API_KEY"]
                .into_iter()
                .find(|n| std::env::var_os(n).is_some())
            {
                let q = q.clone();
                actions = actions.child(
                    Button::new("voice.quick.env")
                        .rounded_full()
                        .label("Use environment key & start")
                        .tooltip(name)
                        .on_activate(
                            reading,
                            cx.listener(move |s, _, w, cx| {
                                if !s.begin_voice_key_read(&q, cx) { return; }
                                let key = std::env::var(name).ok().map(zeroize::Zeroizing::new);
                                s.complete_voice_start(&q, key.as_ref().map(|k| k.as_str()), w, cx);
                            }),
                        ),
                );
            }
            if let Some(path) = q.suggested.clone() {
                let q = q.clone();
                actions = actions.child(
                    Button::new("voice.quick.downloads")
                        .primary()
                        .rounded_full()
                        .label("Use Downloads key & start")
                        .tooltip("Downloads / meta api key.txt")
                        .on_activate(
                            reading,
                            cx.listener(move |s, _, w, cx| {
                                if !s.begin_voice_key_read(&q, cx) { return; }
                                let q = q.clone();
                                let path = path.clone();
                                let job = cx
                                    .background_executor()
                                    .spawn(async move { read_voice_key_file(&path) });
                                cx.spawn_in(w, async move |this, cx| {
                                    let key = job.await;
                                    let _ = this.update_in(cx, |s, w, cx| {
                                        s.complete_voice_start(
                                            &q,
                                            key.as_ref().map(|k| k.as_str()),
                                            w,
                                            cx,
                                        )
                                    });
                                })
                                .detach();
                            }),
                        ),
                );
            }
            actions = actions.child(
                Button::new("voice.quick.file")
                    .rounded_full()
                    .label("Choose file & start")
                    .tooltip("Choose a .txt file with your Meta API key")
                    .on_activate(
                        reading,
                        cx.listener(move |s, _, w, cx| {
                            if !s.begin_voice_key_read(&pending, cx) { return; }
                            let q = pending.clone();
                            let pick = cx.prompt_for_paths(PathPromptOptions {
                                files: true,
                                directories: false,
                                multiple: false,
                                prompt: Some("Select Meta key (.txt)".into()),
                            });
                            cx.spawn_in(w, async move |this, cx| {
                                let path = match pick.await {
                                    Ok(Ok(Some(mut files))) => files.pop(),
                                    _ => None,
                                };
                                let Some(path) = path else {
                                    q.reading.set(false);
                                    let _ = this.update_in(cx, |_, _, cx| cx.notify());
                                    return;
                                };
                                let key = cx
                                    .background_executor()
                                    .spawn(async move { read_voice_key_file(&path) })
                                    .await;
                                let _ = this.update_in(cx, |s, w, cx| {
                                    s.complete_voice_start(
                                        &q,
                                        key.as_ref().map(|k| k.as_str()),
                                        w,
                                        cx,
                                    )
                                });
                            })
                            .detach();
                        }),
                    ),
            );
            actions = actions.child(
                Button::new("voice.quick.guide")
                    .ghost()
                    .rounded_full()
                    .label("Get a key")
                    .tooltip("Open Meta’s API key guide")
                    .on_activate(
                        false,
                        cx.listener(|_, _, _, cx| {
                            cx.open_url("https://dev.meta.ai/docs/authentication")
                        }),
                    ),
            );
        } else if q.cap || q.headset {
            let q = q.clone();
            actions = actions.child(
                Button::new("voice.quick.enable")
                    .primary()
                    .rounded_full()
                    .label(if q.cap {
                        "Enable & start"
                    } else {
                        "Confirm & start"
                    })
                    .on_activate(
                        false,
                        cx.listener(move |s, _, w, cx| s.complete_voice_start(&q, None, w, cx)),
                    ),
            );
        }
        panel
            .when(q.key || q.cap || q.headset, |panel| panel.child(actions))
            .into_any_element()
    }
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn voice_in_progress(&self) -> bool {
        self.composer.voice.live.is_some() || self.composer.voice.call.is_some()
    }
    pub(in crate::ordinary_startup_view) fn composer_transition(
        button: Button,
        send: bool,
        cx: &App,
    ) -> AnyElement {
        let duration = cx.theme().motion.duration_normal;
        let wrap = div().size(px(36.)).flex_shrink_0().child(button);
        if duration.is_zero() {
            return wrap.into_any_element();
        }
        wrap.with_animation(
            if send {
                "composer.send.enter"
            } else {
                "composer.wave.enter"
            },
            Animation::new(duration).with_easing(|t| 1. - (1. - t).powi(3)),
            move |el, t| {
                el.relative()
                    .top(px((if send { 2. } else { -2. }) * (1. - t)))
            },
        )
        .into_any_element()
    }
}

#[cfg(all(test, feature = "standalone"))]
impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn fixture_voice_setup(
        &mut self,
        stage: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (input, revision) = self.voice_target().expect("seeded composer");
        match stage {
            0 => {
                // Exercise both cancellation cases in the real native editor
                // without touching the microphone, a credential or the API.
                for (manual_edit, hidden) in [(false, false), (true, false), (false, true), (true, true)] {
                    input.update(cx, |i, cx| {
                        i.set_value("Keep this", w, cx);
                        i.set_selected_range(5..9, cx);
                    });
                    let mut patch = DictatedRange {
                        original: "Keep this".into(),
                        expected: "Keep this".into(),
                        range: 5..9,
                        caret: 5..9,
                    };
                    assert!(patch.apply(&input, Some("that"), w, cx));
                    let control = VoiceArc::<LiveVoice>::default();
                    self.composer.voice.live = Some(VoiceDraft {
                        hosted: false,
                        patch: Some(patch),
                        input: input.clone(),
                        revision,
                        owner: self.selected.clone(),
                        control: control.clone(),
                        result: None,
                        warning: "",
                    });
                    for chord in ["ctrl-enter", "alt-enter"] {
                        assert!(self.composer_shortcut(&Keystroke::parse(chord).unwrap(), w, cx));
                        assert!(!self.busy() && self.voice_in_progress());
                    }
                    assert!(!self.primary_composer_action(w, cx));
                    if manual_edit {
                        input.update(cx, |i, cx| i.set_value("My edit", w, cx));
                    }
                    if hidden {
                        self.composer.close_review = true;
                        self.reconcile_live_voice(w, cx);
                        self.composer.close_review = false;
                    } else {
                        assert!(self.dismiss_live_voice(w, cx));
                    }
                    assert!(control.cancel.load(Order::Acquire));
                    assert!(!self.voice_in_progress());
                    if manual_edit {
                        assert_eq!(input.read(cx).value(), "My edit");
                    } else {
                        assert_eq!(input.read(cx).value(), "Keep this");
                        assert_eq!(input.read(cx).selected_range(), 5..9);
                    }
                }
                input.update(cx, |i, cx| i.set_value("", w, cx))
            }
            1 | 2 => {
                let call = (stage == 2).then_some(false);
                assert!(self.voice_setup_needed(&input, revision, call, cx));
                let q = self.composer.voice.quick.clone().unwrap();
                assert!(q.cap && q.key && self.voice_start_current(&q));
                assert_eq!(q.headset, stage == 2);
                assert!(self.section == Section::Code && !self.voice_in_progress());
                if stage == 1 {
                    // A double click may only open one picker, and a late
                    // completion after dismissal must not start capture.
                    assert!(self.begin_voice_key_read(&q, cx));
                    assert!(!self.begin_voice_key_read(&q, cx));
                    assert!(self.dismiss_live_voice(w, cx));
                    self.complete_voice_start(&q, None, w, cx);
                    assert!(self.composer.voice.quick.is_none() && !self.voice_in_progress());
                    assert!(self.voice_setup_needed(&input, revision, call, cx));
                }
            }
            3 => {
                assert!(self.dismiss_live_voice(w, cx));
                assert!(self.composer.voice.quick.is_none());
                self.composer.access_picker = Some(self.composer.selection_scope.clone());
            }
            4 => {
                self.composer.access_picker = None;
                let slider = cx.new(|_| {
                    SliderState::new()
                        .min(0.)
                        .max(5.)
                        .step(1.)
                        .default_value(3.)
                });
                let events = cx.subscribe(&slider, |_, _, _: &SliderEvent, _| {});
                self.composer.effort_picker = Some(EffortPicker {
                    slider,
                    _events: events,
                    scope: self.composer.selection_scope.clone(),
                });
            }
            _ => {
                self.composer.effort_picker = None;
                input.update(cx, |i, cx| {
                    i.set_value("Outline the release notes for our next update.", w, cx)
                });
            }
        }
        cx.notify();
    }
}
