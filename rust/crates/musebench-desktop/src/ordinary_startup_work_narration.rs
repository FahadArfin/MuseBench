//! A local Windows voiceover remains in memory until separately approved.
use super::super::{reply_actions::reading, Section};
use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
use musebench_platform::ordinary_profile::WorkSaveError;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

struct Recording {
    script: String,
    voice: String,
    wav: Vec<u8>,
    duration: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Generate,
    Listen,
    Save,
}

pub(super) struct Draft {
    item: String,
    revision: u64,
    generation: u64,
    scope: FocusHandle,
    input: Entity<TextareaState>,
    _watch: Subscription,
    recording: Option<Arc<Recording>>,
    pending: Option<(Action, Arc<AtomicBool>)>,
    status: String,
}
impl Drop for Draft {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Draft {
    fn stop(&self) {
        if let Some((_, cancel)) = &self.pending {
            cancel.store(true, Ordering::Release);
        }
    }

    fn matches(&self, work: &WorkBrowse) -> bool {
        work.generation == self.generation
            && work.selected.as_ref().is_some_and(|(item, rev, doc)| {
                *item == self.item && *rev == self.revision && doc.kind == "video"
            })
    }

    pub(super) fn panel(&self, work: &WorkBrowse, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let busy = self.pending.is_some();
        let locked = busy || work.busy || work.fenced || !self.matches(work);
        let value = self.input.read(cx).value();
        let size = value.encode_utf16().count();
        let input = self.input.clone();
        let mut panel = div().track_focus(&self.scope).flex().flex_col().gap_3()
            .child(div().id("work.narration.title").role(Role::Heading).text_lg().child("Create a voiceover"))
            .child("Windows reads this script locally using the default installed voice. Your script stays in memory. Only the approved WAV is saved to the video project.")
            .child(Textarea::new(&self.input).aria_label("Voiceover script").disabled(locked))
            .child(format!("{size} / 1,500 UTF-16 units · Up to 3 minutes of audio"))
            .child(Button::new("work.narration.generate").label("Create audio preview")
                .on_activate(locked || size > 1500 || value.trim().is_empty(), cx.listener(move |v, _, w, cx| {
                    v.narration_action(&input, Action::Generate, None, w, cx);
                })));
        if let Some(audio) = &self.recording {
            panel = panel.child(format!("{} · {:.1} seconds · {} bytes", audio.voice, audio.duration, audio.wav.len()))
                .child("After saving, select Windows narration.wav on the timeline and choose where to insert it.");
            for (key, label, action) in [
                ("work.narration.listen", "Listen", Action::Listen),
                (
                    "work.narration.save",
                    "Save WAV to video project",
                    Action::Save,
                ),
            ] {
                let reviewed = Arc::downgrade(audio);
                let input = self.input.clone();
                panel = panel.child(Button::new(key).label(label).on_activate(
                    locked,
                    cx.listener(move |v, _, w, cx| {
                        if let Some(recording) = reviewed.upgrade() {
                            v.narration_action(&input, action, Some(recording), w, cx);
                        }
                    }),
                ));
            }
        }
        let input = self.input.clone();
        let saving = matches!(self.pending, Some((Action::Save, _)));
        panel
            .child(
                div()
                    .id("work.narration.status")
                    .role(Role::Status)
                    .child(self.status.clone()),
            )
            .child(
                Button::new("work.narration.cancel")
                    .label(if busy {
                        "Stop"
                    } else {
                        "Discard draft and return"
                    })
                    .on_activate(
                        saving,
                        cx.listener(move |v, _, w, cx| {
                            if !w.is_window_active()
                                || !w.is_visible()
                                || crate::ordinary_startup_view::native_composition()
                            {
                                return;
                            }
                            let Some(draft) =
                                v.work.narration.as_ref().filter(|d| d.input == input)
                            else {
                                return;
                            };
                            match draft.pending {
                                Some((Action::Save, _)) => return,
                                Some(_) => draft.stop(),
                                None => {
                                    v.work.narration_return = Some(draft.scope.clone());
                                    v.work.narration = None;
                                }
                            }
                            cx.notify();
                        }),
                    ),
            )
    }
}

enum Outcome {
    Created(Arc<Recording>),
    Played,
    Saved(u64, Box<WorkDocumentRead>),
    Failed(&'static str),
    Unknown,
}

impl OrdinaryStartupView {
    pub(crate) fn cancel_stale_narration(&self) {
        if let Some(draft) = &self.work.narration {
            if self.section != Section::Work
                || self.opening
                || self.closing
                || !Arc::ptr_eq(&self.saved.profile, &self.work.profile)
                || !draft.matches(&self.work)
            {
                draft.stop();
            }
        }
    }

    pub(super) fn open_narration(
        &mut self,
        item: &str,
        revision: u64,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section != Section::Work
            || !w.is_window_active()
            || !w.is_visible()
            || self.busy()
            || self.opening
            || self.closing
            || crate::ordinary_startup_view::native_composition()
            || !Arc::ptr_eq(&self.saved.profile, &self.work.profile)
            || self.work.has_unsaved()
            || self.work.fenced
            || self
                .work
                .selected
                .as_ref()
                .is_none_or(|(id, rev, doc)| id != item || *rev != revision || doc.kind != "video")
        {
            return;
        }
        let input = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(4, 12)
                .placeholder("Enter the words to speak")
        });
        let watch = cx.subscribe_in(&input, w, |v, input, event, _, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            if let Some(draft) = v.work.narration.as_mut().filter(|d| d.input == *input) {
                draft.stop();
                draft.recording = None;
                draft.status.clear();
                cx.notify();
            }
        });
        self.app_control.suspend_document_frame();
        self.work.visual = None;
        if let Some(panel) = self.work.objects.as_mut() {
            panel.stop_media_inspection();
        }
        input.read(cx).focus_handle(cx).focus(w, cx);
        self.work.narration = Some(Draft {
            item: item.to_owned(),
            revision,
            generation: self.work.generation,
            scope: cx.focus_handle(),
            input,
            _watch: watch,
            recording: None,
            pending: None,
            status: String::new(),
        });
        cx.notify();
    }

    fn narration_action(
        &mut self,
        input: &Entity<TextareaState>,
        action: Action,
        reviewed: Option<Arc<Recording>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.section != Section::Work
            || self.busy()
            || self.work.fenced
            || self.opening
            || self.closing
            || !Arc::ptr_eq(&self.saved.profile, &self.work.profile)
            || !w.is_window_active()
            || !w.is_visible()
            || crate::ordinary_startup_view::native_composition()
            || input.update(cx, |state, cx| state.marked_text_range(w, cx).is_some())
        {
            return;
        }
        let Some(draft) = self
            .work
            .narration
            .as_ref()
            .filter(|d| d.input == *input && d.matches(&self.work) && d.pending.is_none())
        else {
            return;
        };
        let script = input.read(cx).value().to_string();
        if action != Action::Generate
            && !reviewed.as_ref().is_some_and(|a| {
                a.script == script && draft.recording.as_ref().is_some_and(|r| Arc::ptr_eq(r, a))
            })
        {
            return;
        }
        let Some((id, revision, doc)) = &self.work.selected else {
            return;
        };
        let (id, revision, title) = (id.clone(), *revision, doc.title.clone());
        let owner = self.work.owner.clone();
        let Some(draft) = self.work.narration.as_mut() else {
            return;
        };
        let cancel = Arc::new(AtomicBool::new(false));
        draft.pending = Some((action, cancel.clone()));
        draft.status = match action {
            Action::Generate => "Creating narration…",
            Action::Listen => "Playing the reviewed WAV…",
            Action::Save => "Saving the reviewed WAV…",
        }
        .into();
        self.work.busy = true;
        let token = cancel.clone();
        let job = cx.background_executor().spawn(async move {
            let current = || !token.load(Ordering::Acquire);
            if !current() { return Outcome::Failed("Cancelled."); }
            match (action, reviewed) {
                (Action::Generate, _) => {
                    let (wav, voice) = match reading::narration_wav(&script, &token) {
                        Ok(recording) => recording,
                        Err(message) => return Outcome::Failed(message),
                    };
                    let Ok(duration) = OrdinaryWorkLibrary::narration_duration(&wav) else {
                        return Outcome::Failed("This voice did not produce a supported PCM WAV within the duration limit.");
                    };
                    Outcome::Created(Arc::new(Recording {script, wav, voice, duration}))
                }
                (Action::Listen, Some(audio)) => match reading::preview_narration(&audio.wav, &token) {
                    Ok(()) => Outcome::Played,
                    Err(message) => Outcome::Failed(message),
                },
                (Action::Save, Some(audio)) => {
                    // Owner contention is cancellable before any publication
                    // begins. The actual save still uses its cooperative token.
                    let until = Instant::now() + Duration::from_secs(15);
                    let mut guard = loop {
                        if !current() { return Outcome::Failed("Cancelled."); }
                        if Instant::now() >= until { return Outcome::Failed("The video project is busy. Try again."); }
                        match owner.try_lock() {
                            Ok(guard) => break guard,
                            Err(std::sync::TryLockError::Poisoned(_)) => return Outcome::Failed("Reopen the video project."),
                            Err(std::sync::TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(10)),
                        }
                    };
                    let Some(library) = guard.as_mut() else {return Outcome::Failed("Reopen the video project.");};
                    match library.import_narration(&id, revision, audio.wav.clone(), current) {
                        Ok(receipt) => match library.open_written(&receipt, &title, "video") {
                            Ok(doc) => Outcome::Saved(receipt.revision, Box::new(doc)),
                            Err(_) => Outcome::Unknown,
                        },
                        Err(WorkSaveError::Unknown) => Outcome::Unknown,
                        Err(_) => Outcome::Failed("The current video revision or narration could not be verified."),
                    }
                }
                _ => Outcome::Failed("Create an audio preview first."),
            }
        });
        cx.spawn(async move |this, cx| {
            let result = job.await;
            let _ = this.update(cx, |view, cx| {
                view.cancel_stale_narration();
                let work = &mut view.work;
                let Some(draft) = work.narration.as_mut().filter(|d| d.pending.as_ref().is_some_and(|(_, t)| Arc::ptr_eq(t, &cancel))) else {return;};
                draft.pending = None;
                work.busy = false;
                let stopped = cancel.load(Ordering::Acquire);
                match result {
                    Outcome::Unknown => {
                        work.fenced = true;
                        draft.status = "Save unconfirmed. Reopen the workspace to check the video before trying again.".into();
                    }
                    Outcome::Saved(rev, doc) if !stopped => {
                        let item = draft.item.clone();
                        work.narration_return = Some(draft.scope.clone());
                        work.narration = None;
                        work.objects = None;
                        work.media_sources = None;
                        work.selected = Some((item, rev, *doc));
                        work.notice = Some(format!("Voiceover saved in revision {rev}. Select the WAV on the timeline to insert it."));
                    }
                    Outcome::Saved(_, _) => {
                        work.fenced = true;
                        draft.status = "The video changed during saving. Reopen the library to review the saved revision.".into();
                    }
                    _ if stopped => draft.status = "Stopped.".into(),
                    Outcome::Failed(message) => draft.status = message.into(),
                    Outcome::Played => draft.status = "Playback finished.".into(),
                    Outcome::Created(recording) => {
                        draft.recording = Some(recording);
                        draft.status = "Preview ready. Listen or save the WAV.".into();
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
