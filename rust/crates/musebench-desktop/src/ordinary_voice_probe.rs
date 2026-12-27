// Ignored native integration test. The operator supplies two synthetic WAVs.
// Only the device layer is replaced. No chat request or live mic is needed.
thread_local! {
    static VOICE_ACTIONS: std::cell::Cell<[Option<gpui::Point<gpui::Pixels>>; 2]> =
        const { std::cell::Cell::new([None; 2]) };
}

pub(super) fn remember_voice_actions(
    boxes: Vec<gpui::Bounds<gpui::Pixels>>,
    _: &mut Window,
    _: &mut App,
) {
    let mut end = boxes.iter().rev().map(|b| b.center());
    // Waveform (or Send for nonempty text), then the dictation mic.
    VOICE_ACTIONS.set([end.next(), end.next()]);
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn preview_waveform_pointer(
        pressed: bool, w: &mut Window, cx: &mut App,
    ) {
        use ::gpui::{InputEvent as _, MouseButton, MouseDownEvent, MouseMoveEvent};
        let position = VOICE_ACTIONS.get()[0].expect("visible waveform");
        w.defer(cx, move |w, cx| {
            if pressed {
                w.dispatch_event(MouseDownEvent {
                    position, button: MouseButton::Left, modifiers: Default::default(),
                    click_count: 1, first_mouse: false,
                }.to_platform_input(), cx);
            } else {
                w.dispatch_event(MouseMoveEvent {
                    position, pressed_button: None, modifiers: Default::default(),
                }.to_platform_input(), cx);
            }
        });
    }

    pub(in crate::ordinary_startup_view) async fn exercise_voice_composer(
        this: &gpui_kit::WeakEntity<Self>,
        cx: &mut gpui_kit::AsyncWindowContext,
    ) {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use std::{env, fs, path::PathBuf, time::Instant};
        struct RemoveKey<F: Fn()>(F);
        impl<F: Fn()> Drop for RemoveKey<F> {
            fn drop(&mut self) {
                (self.0)()
            }
        }
        let wav = |name: &str| -> VoiceArc<[u8]> {
            let path = PathBuf::from(env::var_os(name).unwrap());
            assert!(path.is_file() && path.metadata().unwrap().len() < 500_000);
            fs::read(path).unwrap().into()
        };
        let dictation = wav("MB_TEST_WAV");
        let conversation = wav("MB_TEST_CALL_WAV");
        let (profile, input, owner, messages, hwnd) = this
            .update_in(cx, |v, w, cx| {
                let RawWindowHandle::Win32(handle) = w.window_handle().unwrap().as_raw() else {
                    panic!("expected native window")
                };
                assert!(!v.busy() && v.agent_call_target().is_none());
                assert!(v.saved.profile.voice_keywords().is_err());
                let (input, _) = v.voice_target().expect("saved composer");
                input.update(cx, |i, cx| {
                    i.set_value("Design note", w, cx);
                    i.set_selected_range(11..11, cx);
                    i.focus(w, cx);
                });
                v.composer.voice.probe_audio = Some(dictation);
                v.composer.voice.headset_ok = true; // silent test sink
                (
                    v.saved.profile.clone(),
                    input,
                    v.selected.clone(),
                    v.messages.len(),
                    handle.hwnd.get(),
                )
            })
            .unwrap();
        let cleanup = RemoveKey(|| {
            let _ = profile.remove_voice_key();
        });
        let screenshot = |name: &str| {
            let jpg = crate::capture_windows::capture_client_jpeg(hwnd).unwrap();
            fs::write(name, jpg).unwrap();
        };
        let configured = env::var("MB_TEST_PRECONFIGURED").as_deref() == Ok("1");
        let press = async |index: usize, cx: &mut gpui_kit::AsyncWindowContext| {
            cx.background_executor()
                .timer(Duration::from_millis(550))
                .await;
            this.update_in(cx, |_, w, cx| {
                crate::ordinary_startup_view::local_cli::private_window::chat_enter::click(
                    VOICE_ACTIONS.get()[index],
                    w,
                    cx,
                )
                .unwrap();
            })
            .unwrap();
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            this.update_in(cx, |v, _, _| {
                assert!(v.composer.voice.quick.is_none());
                assert!(!matches!(v.section, Section::Appearance | Section::Profile));
            })
            .unwrap();
        };
        if configured {
            let path = PathBuf::from(env::var_os("MB_TEST_KEY_FILE").unwrap());
            let text = read_voice_key_file(&path).expect("read test key");
            profile
                .save_voice_key(text.trim_start_matches('\u{feff}').trim(), "")
                .unwrap();
            profile.set_voice_budget_cap(1).unwrap();
            press(1, cx).await;
            this.update_in(cx, |v, _, _| assert!(v.composer.voice.live.is_some()))
                .unwrap();
        } else {
            this.update_in(cx, |v, w, cx| {
                assert!(v.live_voice_shortcut(w, cx), "microphone did not open");
                let q = v
                    .composer
                    .voice
                    .quick
                    .as_ref()
                    .expect("inline setup")
                    .clone();
                assert!(q.key && q.cap && q.call.is_none());
                let path = PathBuf::from(env::var_os("MB_TEST_KEY_FILE").unwrap());
                assert!(
                    q.suggested.as_deref() == Some(path.as_path()),
                    "expected Downloads key file"
                );
                let text = read_voice_key_file(&path).expect("read test key");
                v.complete_voice_start(&q, Some(text.as_str()), w, cx);
                assert!(v.composer.voice.live.is_some(), "dictation did not start");
            })
            .unwrap();
        }
        let started = Instant::now();
        let mut previews = 0;
        let mut previous = String::new();
        let mut captured = false;
        let mut finished_by_mic = false;
        let draft = loop {
            cx.background_executor()
                .timer(Duration::from_millis(70))
                .await;
            let (words, live) = this
                .update_in(cx, |v, w, cx| {
                    assert!(v.selected == owner && v.messages.len() == messages);
                    let live = v.composer.voice.live.as_ref();
                    if let Some(Err(message)) = live.and_then(|v| v.result.as_ref()) {
                        panic!("dictation failed: {message}");
                    }
                    let active = live.is_some();
                    if let Some(draft) = live {
                        let token = draft.control.clone();
                        let frames = token.snapshot().frames;
                        if !finished_by_mic
                            && frames >= 54
                            && input.read(cx).value().to_lowercase().contains("read")
                        {
                            assert!(v.active_mic(&input, cx).is_some());
                            assert!(v.live_voice_shortcut(w, cx));
                            assert!(
                                token.finish.load(Order::Acquire)
                                    && !token.cancel.load(Order::Acquire)
                            );
                            finished_by_mic = true;
                        }
                    }
                    (input.read(cx).value().to_string(), active)
                })
                .unwrap();
            assert!(
                started.elapsed() < Duration::from_secs(32),
                "dictation took too long"
            );
            assert!(words.starts_with("Design note"));
            if !live {
                break words;
            }
            if words.len() > 11 && previous != words {
                previews += 1;
                previous = words;
            }
            if !captured && previous.to_lowercase().contains("blue") {
                screenshot("voice-listening.jpg");
                captured = true;
            }
        };
        let lower = draft.to_lowercase();
        assert!(
            previews >= 2
                && lower.starts_with("design note ")
                && lower.matches("button").count() == 1
        );
        assert!(lower.contains("blue") && lower.contains("read"));
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        assert!(
            finished_by_mic,
            "Expected a second mic press to finalize the draft"
        );
        screenshot("voice-draft.jpg");
        eprintln!("private dictation: {previews} previews, single unsent draft");
        this.update_in(cx, |v, w, cx| {
            assert!(input.read(cx).value().as_ref() == draft);
            input.update(cx, |i, cx| i.set_value("", w, cx));
            v.composer.voice.probe_audio = Some(conversation);
            if !configured {
                v.begin_voice_call(&input, false, w, cx);
            }
            cx.notify();
        })
        .unwrap();
        if configured {
            press(0, cx).await;
        }
        this.update_in(cx, |v, _, _| {
            let call = v
                .composer
                .voice
                .call
                .as_mut()
                .expect("waveform started a call");
            assert!(call.running && call.agent_attempt.is_none());
            // Verify synthesized captions in memory, never persist the transcript.
            call.retain = true;
            call.control.retain.store(true, Order::Release);
        })
        .unwrap();
        let started = Instant::now();
        let mut captioned = false;
        let mut speaking = false;
        let mut metered = false;
        let mut stopped_by_mic = false;
        let mut reply_visible = false;
        let mut answer_final = false;
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(80))
                .await;
            let (partial, playback, ended) = this
                .update_in(cx, |v, _, cx| {
                    assert!(v.selected == owner && v.messages.len() == messages);
                    assert!(input.read(cx).value().is_empty());
                    let call = v.composer.voice.call.as_ref().expect("call session");
                    let (phase, transcript) = call.control.snapshot();
                    answer_final |= transcript
                        .lines()
                        .filter_map(|line| line.strip_prefix("Muse · "))
                        .any(|reply| reply.contains('4') || reply.to_lowercase().contains("four"));
                    if call.ended {
                        assert_eq!(call.notice, "Call ended");
                        assert!(answer_final, "expected a finalized spoken answer");
                    }
                    metered |= call.control.levels().iter().any(|n| *n > 0);
                    let caption = call.reveal.visible.to_lowercase();
                    reply_visible |= caption.contains("four") || caption.contains('4');
                    (!caption.is_empty(), phase == "Speaking", call.ended)
                })
                .unwrap();
            if partial && !captioned {
                cx.background_executor()
                    .timer(Duration::from_millis(190))
                    .await;
                screenshot("voice-call.jpg");
                captioned = true;
            }
            if playback && !speaking && reply_visible {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                screenshot("voice-reply.jpg");
                speaking = true;
            }
            // A visible partial can precede both the final transcript and the
            // remaining audio packets. Exercise Stop after the speaker drains.
            if !playback && speaking && answer_final && !stopped_by_mic && !ended {
                this.update_in(cx, |v, _, cx| {
                    let call = v.composer.voice.call.as_ref().unwrap();
                    let token = call.control.clone();
                    assert!(v.active_mic(&input, cx).is_some());
                    v.end_active_call(&token, cx);
                    assert!(token.cancel.load(Order::Acquire));
                    stopped_by_mic = true;
                })
                .unwrap();
            }
            if ended {
                break;
            }
            assert!(
                started.elapsed() < Duration::from_secs(32),
                "call took too long"
            );
        }
        assert!(captioned && metered && speaking && stopped_by_mic && reply_visible);
        drop(cleanup);
        assert!(profile.voice_keywords().is_err());
        fs::write("voice-verified.json", serde_json::to_vec(&serde_json::json!({
            "oneClick": configured,
            "previews": previews, "singleUnsentDraft": true, "spokenAnswer": true, "keyRemoved": true,
            "replyCaption": reply_visible, "finishMic": finished_by_mic, "stopMic": stopped_by_mic
        })).unwrap()).unwrap();
    }
}
