use super::*;
use musebench_platform::ordinary_profile::FileCommentSpeech;
use musebench_platform::windows_speech::capture::{capture_window, SpeechCaptureError};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct NoteVoice {
    token: Option<Arc<AtomicBool>>,
    unsaved: Option<String>,
}
impl NoteVoice {
    pub(super) fn has_unsaved(&self) -> bool {
        self.unsaved.is_some()
    }
    pub(super) fn busy(&self) -> bool {
        self.token.is_some()
    }
    pub(super) fn stop(&self) {
        if let Some(t) = &self.token {
            t.store(true, Ordering::Release);
        }
    }
    fn owns(&self, t: &Arc<AtomicBool>) -> bool {
        self.token.as_ref().is_some_and(|s| Arc::ptr_eq(s, t))
    }
}
impl Drop for NoteVoice {
    fn drop(&mut self) {
        self.stop();
    }
}

impl OrdinaryStartupView {
    pub(super) fn comment_voice_controls(&self, cx: &mut Context<Self>) -> Div {
        let v = self.document_viewer.as_ref().unwrap();
        let voice = &v.comments.voice;
        let mut group = div().flex().flex_wrap().gap_2();
        if voice.busy() {
            group = group.child(
                Button::new("ordinary.document.voice.stop")
                    .label("Stop comment dictation")
                    .on_activate(
                        false,
                        cx.listener(|s, _, _, cx| {
                            if let Some(v) = &s.document_viewer {
                                v.comments.voice.stop();
                                cx.notify();
                            }
                        }),
                    ),
            );
        } else {
            group = group
                .child(
                    Button::new("ordinary.document.voice.start")
                        .label("Dictate file comment").tooltip("Requires Windows dictation in Settings › Voice")
                        .on_activate(
                            v.comments.writing || !self.windows_dictation_enabled(),
                            cx.listener(|s, _, w, cx| s.file_note_speech(true, w, cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.document.voice.recover")
                        .label("Recover dictated text")
                        .on_activate(
                            v.comments.writing,
                            cx.listener(|s, _, w, cx| s.file_note_speech(false, w, cx)),
                        ),
                );
        }
        if let Some(words) = voice.unsaved.clone() {
            group = group.child(
                Button::new("ordinary.document.voice.copy")
                    .label("Copy unsaved dictated words")
                    .on_activate(
                        false,
                        cx.listener(move |_, _, _, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(words.clone()))
                        }),
                    ),
            );
            group = group.child(
                Button::new("ordinary.document.voice.dismiss")
                    .label("Discard unsaved dictated words")
                    .on_activate(
                        false,
                        cx.listener(|s, _, _, cx| {
                            if let Some(v) = &mut s.document_viewer {
                                v.comments.voice.unsaved = None;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        group
    }
    fn file_note_speech(&mut self, record: bool, w: &mut Window, cx: &mut Context<Self>) {
        if (record && !self.windows_dictation_enabled()) || self.composer.speech_recording()
            || self.section != Section::Code
            || self.selected != self.saved.sidebar.active
            || self.closing
            || self.opening
        {
            return;
        }
        let Some(v) = &mut self.document_viewer else {
            return;
        };
        let Some(point) = v.comments.point else {
            return;
        };
        if !v.comments.active || v.comments.voice.busy() || v.comments.voice.has_unsaved() || v.comments.writing || v.pending {
            return;
        }
        if record && (!w.is_visible() || !w.is_window_active()) {
            v.notice = "Focus this window before starting the microphone.".into();
            cx.notify();
            return;
        }
        let Ok(handle) = raw_window_handle::HasWindowHandle::window_handle(w) else {
            return;
        };
        let raw_window_handle::RawWindowHandle::Win32(win32) = handle.as_raw() else {
            return;
        };
        let hwnd = win32.hwnd.get();
        let Some(folder) = v.project.as_ref().and_then(|p| p.owner.clone()) else {
            return;
        };
        let Some((sha, source)) = v
            .snapshot
            .as_ref()
            .and_then(|s| Some((s.sha.clone(), s.comment_source.clone()?)))
        else {
            return;
        };
        let serial = v.serial;
        let index = v.comments.rows.len();
        let token = Arc::new(AtomicBool::new(false));
        v.comments.voice.token = Some(token.clone());
        let note = v.comments.note.clone();
        note.read(cx).focus_handle(cx).focus(w, cx);
        v.notice = if record {
            "Starting on-device comment dictation…"
        } else {
            "Checking stored dictation for this comment…"
        }
        .into();
        let started = Arc::new(AtomicBool::new(false));
        let recipient=self.selected.clone();
        if record {
            let observing = token.clone();
            let listening = started.clone();
            let selection = recipient.clone();
            cx.spawn_in(w, async move |this, cx| {
                let mut announced = false;
                while !observing.load(Ordering::Acquire) {
                    cx.background_executor()
                        .timer(Duration::from_millis(50))
                        .await;
                    let live = this
                        .update_in(cx, |s, w, cx| {
                            let Some(v) = s.document_viewer.as_mut() else {
                                return false;
                            };
                            let valid = v.serial == serial
                                && v.comments.voice.owns(&observing)
                                && v.comments.point == Some(point)
                                && v.comments.note.read(cx).focus_handle(cx).is_focused(w)
                                && w.is_visible()
                                && w.is_window_active()
                                && !s.closing
                                && s.selected == selection;
                            if valid && !announced && listening.load(Ordering::Acquire) {
                                announced = true;
                                v.notice =
                                    "Listening for a file comment. Stop when finished.".into();
                                cx.notify();
                            }
                            valid
                        })
                        .unwrap_or(false);
                    if !live {
                        observing.store(true, Ordering::Release);
                    }
                }
            })
            .detach();
        }
        let signal = token.clone();
        let job = cx.background_executor().spawn(async move {
            let deadline = || Instant::now() + Duration::from_secs(4);
            let mut review =
                FileCommentSpeech::open(folder, &source, &sha, index, point.0, deadline())
                    .map_err(|_| "The selected file, chat or speech recovery changed.")?;
            let mut unsaved = None;
            let mut message = None;
            if record {
                if review.has_text() {
                    return Err(
                        "Recover the stored dictation for this comment before recording again.",
                    );
                }
                review.admit(deadline()).map_err(|_| {
                    "The selected file or speech recovery cannot accept a recording."
                })?;
                let outcome = capture_window(hwnd, &signal, &started, |words| {
                    if review.retain(words, deadline()).is_err() {
                        unsaved = Some(words.to_owned());
                        false
                    } else {
                        true
                    }
                });
                message = match outcome {
                    Ok(()) => None,
                    Err(SpeechCaptureError::Foreground) => {
                        Some("Recording stopped when focus changed.")
                    }
                    Err(SpeechCaptureError::Unavailable) => {
                        Some("An on-device speech recognizer is unavailable.")
                    }
                    Err(SpeechCaptureError::Recognition) => {
                        Some("Windows could not complete comment dictation.")
                    }
                    Err(SpeechCaptureError::Retention) => {
                        Some("Recording stopped at the speech or storage limit.")
                    }
                };
            }
            Ok::<_, &'static str>((review, unsaved, message))
        });
        cx.spawn_in(w,async move |this,cx|{
            let result=job.await;token.store(true,Ordering::Release);
            let commit=this.update_in(cx,|s,w,cx|{
                let v=s.document_viewer.as_mut().filter(|v|v.serial==serial&&v.comments.voice.owns(&token))?;
                v.comments.voice.token=None;
                if v.comments.point!=Some(point)||s.selected!=recipient||s.saved.sidebar.active!=recipient||!w.is_visible()||!w.is_window_active(){
                    if let Ok((_,Some(words),_))=result{v.comments.voice.unsaved=Some(words);}
                    v.notice="The file comment lost focus. Return to this note and choose Recover dictated text.".into();cx.notify();return None;
                }
                let (review,unsaved,message)=match result{
                    Ok(r)=>r,Err(reason)=>{v.notice=reason.into();cx.notify();return None;}
                };
                if let Some(words)=unsaved{v.comments.voice.unsaved=Some(words);}
                let note=v.comments.note.read(cx).value().to_string();
                let Some(insert)=review.insertion(&note)else{
                    v.notice=if review.has_text(){"The comment is full. Shorten it and choose Recover dictated text."}
                        else{message.unwrap_or(if record{"Recording stopped without recognized words."}else{"No stored dictation for this comment."})}.into();cx.notify();return None;
                };
                v.comments.note.update(cx,|field,cx|field.set_value(insert.text().to_owned(),w,cx));
                let displayed=v.comments.note.read(cx).value().to_string();
                v.comments.voice.token=Some(token.clone());v.notice="Adding dictated text to the comment…".into();cx.notify();
                Some((review,insert,displayed,message))
            }).ok().flatten();
            if let Some((mut review,insert,displayed,message))=commit{
                let confirmed=cx.background_executor().spawn(async move{
                    review.acknowledge(insert,&displayed,Instant::now()+Duration::from_secs(4)).map(|_|review.has_text())
                }).await;
                let _=this.update_in(cx,|s,_,cx|{
                    if let Some(v)=s.document_viewer.as_mut().filter(|v|v.serial==serial&&v.comments.voice.owns(&token)){
                        v.comments.voice.token=None;
                        v.notice=match confirmed{
                            Ok(true)=>"Dictated text added. Shorten the note to recover additional words.",
                            Ok(false)=>message.unwrap_or("Dictated text added to this comment."),
                            Err(_)=>"The text is in the note. Its stored recovery could not be confirmed."
                        }.into();cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }
}
