use super::*;
use musebench_platform::windows_speech::capture::{capture_window, SpeechCaptureError};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc, Arc,
};

impl OrdinaryStartupView {
    pub(super) fn microphone_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        div().flex().flex_col().gap_1()
            .child(div().text_sm().text_color(cx.theme().muted_foreground)
                .child("Up to 60 seconds. Transcribe sends audio to Meta using API credits. Leaving this panel cancels recording."))
            .child(div().flex().flex_wrap().gap_2()
                .child(Button::new("ordinary.speech.muse.start").label("Record with Muse Voice")
                    .on_activate(disabled,cx.listener(|this,_,w,cx|this.record_for_review(true,w,cx))))
                .when(self.windows_dictation_enabled(), |row| row.child(
                    Button::new("ordinary.speech.device.start").label("Windows dictation")
                        .on_activate(disabled,cx.listener(|this,_,w,cx|this.record_for_review(false,w,cx))))))
    }
    fn record_for_review(&mut self, paid: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.composer.voice.live.is_some() {return;}
        if (!paid && !self.windows_dictation_enabled()) || self.section != Section::Code
            || self.closing
            || self.opening
            || self.busy()
            || !w.is_visible()
            || !w.is_window_active()
            || self.composer.state != State::Ready
            || self.composer.bound != self.selected
            || self.composer.close_review
            || self.composer.composing(w, cx)
            || self.composer.voice.has_input(w, cx)
        {
            return;
        }
        let Some(binding) = self.selected.clone() else { return; };
        let pane = &mut self.composer.voice;
        if !pane.open
            || pane
                .review
                .as_ref()
                .is_none_or(|r| r.source() != SpeechRecoverySource::Native || r.inserted())
        {
            return;
        }
        let Ok(window) = w.window_handle() else {
            return;
        };
        let RawWindowHandle::Win32(win32) = window.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get();
        w.focus(&pane.focus, cx);
        if !pane.focus.is_focused(w) {
            return;
        }
        let Some(owner) = self.composer.owner.take() else {
            return;
        };
        let mut review = pane.review.take().expect("reviewed native speech");
        let cancel = Arc::new(AtomicBool::new(false));
        let request = paid.then(|| Arc::new(PaidCapture::default()));
        let profile = self.saved.profile.clone();
        pane.capture = Some(ActiveCapture {
            paid: request.clone(),
            cancel: cancel.clone(),
        });
        pane.confirm = false;
        pane.notice = "Preparing microphone…".into();
        let generation = pane.generation.clone();
        let started = Arc::new(AtomicBool::new(false));
        let listening = started.clone();
        let guard = cancel.clone();
        let monitor_binding = binding.clone();
        cx.spawn_in(w, async move |this, cx| {
            let mut announced = false;
            let mut last_phase = 0;
            while !guard.load(Ordering::Acquire) {
                cx.background_executor()
                    .timer(Duration::from_millis(35))
                    .await;
                let valid = this
                    .update_in(cx, |this, w, cx| {
                        let valid = this.composer
                            .voice
                            .capture
                            .as_ref()
                            .is_some_and(|active| Arc::ptr_eq(&guard, &active.cancel))
                            && this.composer.voice.open
                            && (this.composer.voice.focus.is_focused(w)
                                || (paid && this.composer.voice.focus.contains_focused(w,cx)))
                            && w.is_visible()
                            && w.is_window_active()
                            && this.selected.as_ref() == Some(&monitor_binding)
                            && this.section == Section::Code
                            && !this.closing
                            && !this.opening;
                        if valid && paid && !guard.load(Ordering::Acquire) {
                            if let Some(request) = this.composer.voice.capture.as_ref().and_then(|c| c.paid.as_ref()) {
                                let phase = request.phase.load(Ordering::Acquire);
                                if phase != last_phase {
                                    last_phase = phase;
                                    this.composer.voice.notice = match phase {
                                        1 => "Recording · Stop & transcribe uses API credits.",
                                        2 => "Recording stopped at 60 seconds. Transcribe within 30 seconds or the audio will be discarded.",
                                        _ => "Transcribing with Meta · Canceling may still use API credits.",
                                    }.into();
                                    cx.notify();
                                }
                            }
                        }
                        if valid && !announced
                            && listening.load(Ordering::Acquire)
                            && !guard.load(Ordering::Acquire)
                        {
                            announced = true;
                            this.composer.voice.notice =
                                "Recording on this device. Moving focus stops recording.".into();
                            cx.notify();
                        }
                        valid
                    })
                    .unwrap_or(false);
                if !valid {
                    guard.store(true, Ordering::Release);
                }
            }
        })
        .detach();
        let capture_token = cancel.clone();
        let job = cx.background_executor().spawn(async move {
            let mut unconfirmed = Vec::new();
            let mut storage_issue = None;
            let mut paid_status = None;
            let deadline = || Instant::now() + Duration::from_secs(5);
            let result = if let Err(error) = review.admit_capture(&owner, deadline()) {
                storage_issue = Some(error);
                Err(SpeechCaptureError::Retention)
            } else if let Some(request) = request {
                paid_status = Some(match profile.dictate_with_muse(hwnd,&cancel,&request.finish,&request.phase) {
                    Ok(words) => {
                        unconfirmed.push(words);
                        "Review and edit your transcript before saving it. Nothing was sent to chat."
                    }
                    Err(message) => message,
                });
                Ok(())
            } else {
                let (send, received) = mpsc::sync_channel::<String>(8);
                let signal = cancel.clone();
                // A slow disk receipt must never prevent prompt foreground revocation.
                let listener = std::thread::spawn(move || {
                    let mut overflow = None;
                    let result = capture_window(hwnd, &signal, &started, |words| {
                        match send.try_send(words.to_owned()) {
                            Ok(()) => true,
                            Err(
                                mpsc::TrySendError::Full(words)
                                | mpsc::TrySendError::Disconnected(words),
                            ) => {
                                overflow = Some(words);
                                false
                            }
                        }
                    });
                    (result, overflow)
                });
                for words in received {
                    if storage_issue.is_none() {
                        if let Err(issue) = review.retain_text(&owner, &words, deadline()) {
                            storage_issue = Some(issue);
                            cancel.store(true, Ordering::Release);
                            unconfirmed.push(words);
                        }
                    } else {
                        unconfirmed.push(words);
                    }
                }
                let (result, overflow) = listener
                    .join()
                    .unwrap_or((Err(SpeechCaptureError::Recognition), None));
                unconfirmed.extend(overflow);
                result
            };
            cancel.store(true, Ordering::Release);
            (owner, review, result, storage_issue, unconfirmed.join(" "), paid_status)
        });
        cx.spawn_in(w,async move|this,cx|{
            let (owner,review,recorded,storage,unconfirmed,paid_status)=job.await;
            let _=this.update_in(cx,|this,w,cx|{
                let current = same_voice_generation(&this.composer.voice.generation, &generation)
                    && this.composer.bound.as_ref() == Some(&binding)
                    && this.composer.state == State::Ready
                    && this.composer.owner.is_none()
                    && this.composer.voice.capture.as_ref().is_some_and(|active| Arc::ptr_eq(&active.cancel, &capture_token));
                if !current {
                    this.composer.voice.defer_words(binding, unconfirmed);
                    cx.notify();
                    return;
                }
                this.composer.voice.capture.take();
                this.composer.voice.review=Some(review);
                this.composer.owner=Some(owner);
                if !unconfirmed.is_empty(){
                    this.composer.voice.words_owner = Some(binding.clone());
                    this.composer.voice.text.update(cx,|i,cx| {
                        let previous = i.value().to_string();
                        let words = if previous.is_empty() { unconfirmed } else { format!("{previous} {unconfirmed}") };
                        i.set_value(words,w,cx)
                    });
                }
                this.composer.voice.notice=match storage{
                    Some(ColdComposerError::Unknown)=>{this.composer.state=State::Unknown;"Speech storage could not be confirmed. Review the recovered and unsaved words before closing."},
                    Some(ColdComposerError::Stale)=>{this.composer.state=State::Stale;"The saved chat or recovery changed. Reload the draft and compare the transcript."},
                    Some(ColdComposerError::Unsupported)=>"There is insufficient room for this recording or transcript. Review existing speech first.",
                    None=>paid_status.unwrap_or(match recorded{
                        Ok(())=>"Recording stopped. Any recognized words are saved for review.",
                        Err(SpeechCaptureError::Foreground)=>"Recording was canceled when focus changed.",
                        Err(SpeechCaptureError::Unavailable)=>"A supported Microsoft on-device speech recognizer could not be opened.",
                        Err(SpeechCaptureError::Recognition)=>"Windows could not complete recording. Review any words already saved.",
                        Err(SpeechCaptureError::Retention)=>"Recording stopped at the speech limit. Review saved and unsaved words.",
                    }),
                }.into();
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
