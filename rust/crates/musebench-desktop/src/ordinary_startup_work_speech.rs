use super::*;
use musebench_platform::ordinary_profile::{SpeechJob, SpeechReview};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct State {
    token: Arc<()>,
    live: Arc<AtomicBool>,
    review: Option<SpeechReview>,
    jobs: Vec<SpeechJob>,
    block_send: bool,
    index: usize,
    page: usize,
    matched: Option<usize>,
    search_status: Option<String>,
    message: Option<String>,
}
impl State {
    pub(super) fn clear_search(&mut self) {
        self.matched = None;
        self.search_status = None;
    }
}
impl Drop for State {
    fn drop(&mut self) {
        self.live.store(false, Ordering::Release);
    }
}
#[derive(Clone, Copy)]
enum Step {
    Review,
    Send,
    History,
}

fn completion_matches(generation: u64, started: u64, token: &Arc<()>, expected: &Arc<()>) -> bool {
    generation == started && Arc::ptr_eq(token, expected)
}

fn perform(
    v: &mut OrdinaryStartupView,
    token: &Arc<()>,
    step: Step,
    cx: &mut Context<OrdinaryStartupView>,
) {
    if v.work.fenced || v.work.busy || v.work.has_unsaved() || v.closing {
        return;
    }
    let Some((item, rev, doc)) = &v.work.selected else {
        return;
    };
    let (item, rev) = (item.clone(), *rev);
    let Some(index) = doc.controls.timeline.as_ref().map(|t| t.index.clone()) else {
        return;
    };
    let Some(form) = active(v) else { return };
    if form.speech.block_send && !matches!(step, Step::History) { return; }
    if !Arc::ptr_eq(token, &form.speech.token) {
        return;
    }
    let Some(asset) = form.asset.clone() else {
        return;
    };
    let confirmed = if matches!(step, Step::Send) {
        let Some(review) = form
            .speech
            .review
            .take()
            .filter(|r| r.matches(&item, rev, &asset.id, &asset.hash))
        else {
            return;
        };
        Some(review)
    } else {
        None
    };
    let blocked = form.speech.block_send || matches!(step, Step::Send);
    form.speech = State::default();
    form.speech.block_send = blocked;
    form.speech.live.store(true, Ordering::Release);
    let live = form.speech.live.clone();
    let identity = form.speech.token.clone();
    form.speech.message = Some(
        match step {
            Step::Review => "Checking the saved recording and API billing…",
            Step::Send => "Transcribing the reviewed recording. Keep this workspace open.",
            Step::History => "Reading local transcription jobs…",
        }
        .into(),
    );
    v.work.busy = true;
    let generation = v.work.generation;
    let owner = v.work.owner.clone();
    let requested = asset.clone();
    let worker = cx.background_executor().spawn(async move {
        let current = || live.load(Ordering::Acquire);
        let guard = owner.try_lock().map_err(|_| "The workspace is busy or unavailable. After the current operation finishes, read local transcription jobs before trying again.".to_owned())?;
        let library = guard.as_ref().ok_or_else(|| "Reopen the Work library.".to_owned())?;
        if !current() {
            return Err("The reviewed recording changed.".to_owned());
        }
        if matches!(step, Step::Review) {
            let jobs = library.speech_jobs(&item, rev, &asset.id, &asset.hash)
                .map_err(|_| "Could not verify saved transcription jobs. Inspect the journal before uploading.".to_owned())?;
            if jobs.iter().any(|job| !speech_job_settled(job)) {
                return Ok((None, jobs, None));
            }
            return match library.review_speech(&item, rev, &asset.id, &asset.hash, current) {
                Ok(review) => Ok((Some(review), Vec::new(), None)),
                Err(message) => Ok((None, jobs, Some(message))),
            };
        }
        let failure = confirmed.and_then(|review| library.send_speech(review, current).err());
        let jobs = library.speech_jobs(&item, rev, &asset.id, &asset.hash)
            .map_err(|_| {
                let guidance = "The saved jobs could not be read. Check the journal before uploading again.";
                failure.map_or_else(|| guidance.to_owned(), |message| format!("{message} {guidance}"))
            })?;
        Ok((None, jobs, failure))
    });
    cx.spawn(async move |view, cx| {
        let result = worker.await;
        let _ = view.update(cx, |v, cx| {
            let current_generation = v.work.generation;
            if current_generation != generation || !v
                .work
                .selected
                .as_ref()
                .and_then(|(_, _, doc)| doc.controls.timeline.as_ref())
                .is_some_and(|t| Arc::ptr_eq(&index, &t.index))
            {
                return;
            }
            let Some(form) = active(v) else { return };
            if !completion_matches(current_generation, generation, &form.speech.token, &identity)
                || form.asset.as_ref() != Some(&requested)
            {
                return;
            }
            v.work.busy = false;
            let Some(form) = active(v) else { return };
            let state = &mut form.speech;
            state.message = match result {
                Ok((review, jobs, failure)) => {
                    let empty = review.is_none() && jobs.is_empty();
                    state.block_send = jobs.iter().any(|job| !speech_job_settled(job));
                    state.review = review;
                    state.jobs = jobs;
                    if let Some(message) = failure {
                        Some(format!("{message} No automatic retry was sent."))
                    } else if state.block_send {
                        Some("A transcription outcome remains unresolved and may have been charged. Check provider billing or support; no new upload is available for this recording.".into())
                    } else { empty.then(|| "No saved transcription jobs for this recording.".into()) }
                }
                Err(message) => {
                    state.block_send = true;
                    Some(message.into())
                },
            };
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

fn speech_job_settled(job: &SpeechJob) -> bool {
    matches!((job.status.as_str(), job.remote_outcome.as_str()),
        ("completed", "completed") | ("failed", "rejected") | ("cancelled", "cancelled"))
}

fn speech_turns(job: &SpeechJob) -> Option<&[serde_json::Value]> {
    job.import.as_ref().map(|plan| plan.turns.as_slice())
        .or_else(|| job.historical_turns.as_ref().map(|turns| turns.as_slice()))
}

// Search one bounded, already-loaded transcript, wrapping once at the end.
fn next_matching_turn(turns: &[serde_json::Value], text: &str, after: Option<usize>) -> Option<usize> {
    if turns.len() > 10_000 || text.encode_utf16().count() > 200 { return None; }
    let query = musebench_core::history_find::LiteralQuery::new(text)?;
    let start = after.filter(|i| *i < turns.len()).map_or(0, |i| i + 1);
    (start..turns.len()).chain(0..start).find(|&i| {
        turns[i]["text"].as_str().is_some_and(|value| query.contains(value))
    })
}

fn speech_job_label(job: &SpeechJob) -> &'static str {
    if job.not_sent { return "Local failure · recording not uploaded"; }
    match (job.status.as_str(), job.remote_outcome.as_str()) {
        ("completed", "completed") => "Completed",
        ("failed", "rejected") => "Provider declined request",
        ("cancelled", "cancelled") => "Cancelled",
        (_, "completed") => "Provider completed · local transcript unconfirmed",
        _ => "Outcome unconfirmed",
    }
}

pub(super) fn render(
    form: &Form,
    busy: bool,
    tick: Option<u32>,
    cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let s = &form.speech;
    let mut panel = div()
        .id("work.video.speech")
        .flex()
        .flex_col()
        .gap_1()
        .child("Muse Voice transcription");
    let action = |key: &'static str,
                  label: &'static str,
                  step: Step,
                  cx: &mut Context<OrdinaryStartupView>| {
        let token = s.token.clone();
        Button::new(key).label(label).on_activate(
            busy || s.block_send && !matches!(step, Step::History),
            cx.listener(move |v, _, _, cx| perform(v, &token, step, cx)),
        )
    };
    if let Some(message) = &s.message {
        panel = panel.child(
            div()
                .id("work.video.speech.message")
                .role(Role::Status)
                .child(message.clone()),
        );
    }
    if let Some(review) = &s.review {
        let token = s.token.clone();
        return panel.child(format!("{} · {:.1} seconds · {} bytes",review.name(),review.seconds(),review.bytes()))
            .child("This sends the entire recording to Meta using the selected Muse API billing connection. Charges may apply. Once sent, the request cannot be cancelled.")
            .child(div().flex().flex_wrap().gap_2()
                .child(action("work.video.speech.confirm","Upload and transcribe once",Step::Send,cx))
                .child(Button::new("work.video.speech.cancel").label("Cancel").on_activate(busy,cx.listener(move|v,_,_,cx|{
                    if let Some(f)=active(v).filter(|f|Arc::ptr_eq(&token,&f.speech.token)){
                        f.speech=State::default();cx.notify();
                    }
                }))));
    }
    panel = panel.child(
        div()
            .flex()
            .flex_wrap()
            .gap_2()
            .child(action(
                "work.video.speech.jobs",
                "Open saved transcription jobs",
                Step::History,
                cx,
            ))
            .child(action(
                "work.video.speech.review",
                "Review new paid transcription",
                Step::Review,
                cx,
            )),
    );
    let Some(job) = s.jobs.get(s.index) else {
        return panel;
    };
    panel = panel.child(format!(
        "Job {} of {} · {} · revision {} · {}",
        s.index + 1,
        s.jobs.len(),
        job.created,
        job.revision,
        speech_job_label(job)
    ));
    let navigate =
        |label: &'static str, index: usize, page: usize, cx: &mut Context<OrdinaryStartupView>| {
            let token = s.token.clone();
            Button::new(label).label(label).on_activate(
                busy,
                cx.listener(move |v, _, _, cx| {
                    if let Some(f) = active(v).filter(|f| Arc::ptr_eq(&token, &f.speech.token)) {
                        if f.speech.index != index { f.speech.clear_search(); }
                        f.speech.index = index;
                        f.speech.page = page;
                        cx.notify();
                    }
                }),
            )
        };
    if s.index > 0 {
        panel = panel.child(navigate("Newer transcription", s.index - 1, 0, cx));
    }
    if s.index + 1 < s.jobs.len() {
        panel = panel.child(navigate("Older transcription", s.index + 1, 0, cx));
    }
    let Some(turns) = speech_turns(job) else {
        return panel.child(match job.status.as_str() {
            "interrupted" | "running" | "cancelling" => {
                "The outcome is unresolved and may have incurred a charge. Check saved job status or provider billing. No retry will be sent."
            }
            _ => "This job has no completed transcript.",
        });
    };
    if turns.is_empty() {
        return panel.child("No speech was detected.");
    }
    if job.import.is_none() {
        panel = panel.child("Saved transcript from an earlier revision. You can review and copy its text locally.");
    }
    let token = s.token.clone();
    let selected = s.index;
    panel = panel.child(Input::new(&form.transcript_search)
        .aria_label("Find in saved transcript").disabled(busy))
        .child(Button::new("work.video.speech.find_next").label("Find next turn").on_activate(
            busy, cx.listener(move |v, _, _, cx| {
                if v.work.busy || v.work.fenced || v.closing { return; }
                let Some(f) = active(v).filter(|f| Arc::ptr_eq(&token, &f.speech.token) && f.speech.index == selected) else { return };
                let text = f.transcript_search.read(cx).value().to_string();
                let Some(turns) = f.speech.jobs.get(selected).and_then(speech_turns) else { return };
                let found = next_matching_turn(turns, &text, f.speech.matched);
                f.speech.matched = found;
                f.speech.search_status = Some(if text.is_empty() {
                    "Enter text to find in this transcript.".into()
                } else if let Some(index) = found {
                    f.speech.page = index / 8;
                    format!("Match at turn {} of {}.", index + 1, turns.len())
                } else {
                    "No matching turn in this transcript.".into()
                });
                cx.notify();
            }),
        ));
    if let Some(status) = &s.search_status {
        panel = panel.child(div().id("work.video.speech.search.status").role(Role::Status).child(status.clone()));
    }
    let mut rows = div()
        .id("work.video.speech.turns")
        .flex()
        .flex_col()
        .gap_1()
        .max_h(px(230.))
        .overflow_y_scroll();
    for (i, t) in turns.iter().enumerate().skip(s.page * 8).take(8) {
        rows = rows.child(format!(
            "{}{} · {:.2}–{:.2} s\n{}",
            if s.matched == Some(i) { "Match · " } else { "" },
            i + 1,
            t["start"].as_f64().unwrap_or_default(),
            t["end"].as_f64().unwrap_or_default(),
            t["text"].as_str().unwrap_or_default()
        ));
    }
    panel = panel.child(rows);
    if s.page > 0 {
        panel = panel.child(navigate(
            "Previous transcript page",
            s.index,
            s.page - 1,
            cx,
        ));
    }
    if (s.page + 1) * 8 < turns.len() {
        panel = panel.child(navigate("Next transcript page", s.index, s.page + 1, cx));
    }
    let token = s.token.clone();
    let selected = s.index;
    panel = panel.child(Button::new("work.video.speech.copy").label("Copy complete saved transcript").on_activate(
        busy,
        cx.listener(move |v, _, _, cx| {
            if v.work.busy || v.closing { return; }
            let Some(f) = active(v).filter(|f| Arc::ptr_eq(&token, &f.speech.token) && f.speech.index == selected) else { return; };
            let Some(turns) = f.speech.jobs.get(selected).and_then(speech_turns) else { return; };
            let text = turns.iter().filter_map(|t| t["text"].as_str()).collect::<Vec<_>>().join("\n");
            if text.is_empty() { return; }
            f.speech.message = Some("Saved transcript copied locally. No recording was uploaded.".into());
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            cx.notify();
        }),
    ));
    let Some(plan) = &job.import else { return panel; };
    panel = panel.child(format!(
        "Append all {} captions and keep the existing captions.",
        plan.turns.len()
    ));
    for (label, offset) in [
        ("Append at start", Some(0)),
        ("Append at playhead", tick.filter(|n| *n > 0)),
    ] {
        let Some(offset) = offset else { continue };
        let plan = plan.clone();
        let token = s.token.clone();
        panel = panel.child(Button::new(label).label(label).on_activate(
            busy,
            cx.listener(move |v, _, _, cx| {
                let Some(f) = active(v).filter(|f| Arc::ptr_eq(&token, &f.speech.token)) else {
                    return;
                };
                if !f
                    .speech
                    .jobs
                    .get(f.speech.index)
                    .and_then(|j| j.import.as_ref())
                    .is_some_and(|p| Arc::ptr_eq(p, &plan))
                {
                    return;
                }
                let mut edit = plan.clone();
                Arc::make_mut(&mut edit).offset = u64::from(offset);
                v.work.apply_direct(
                    v.saved.inputs.work_package(),
                    DirectEdit::Manage(Action::Timeline(Change::AppendTranscript(edit))),
                    "Transcript captions appended",
                    cx,
                );
            }),
        ));
    }
    panel
}

#[cfg(test)]
mod transcript_search_tests {
    use super::{completion_matches, next_matching_turn};
    use std::sync::Arc;
    #[test]
    fn late_speech_completion_rejects_replaced_workspace_or_request() {
        let token = Arc::new(());
        assert!(completion_matches(4, 4, &token, &token));
        assert!(!completion_matches(5, 4, &token, &token));
        assert!(!completion_matches(4, 4, &Arc::new(()), &token));
    }
    #[test]
    fn searches_and_wraps_with_bounds() {
        let rows = vec![serde_json::json!({"text":"First hello"}), serde_json::json!({"text":"Other"}), serde_json::json!({"text":"HELLO again"})];
        assert_eq!(next_matching_turn(&rows, "hello", None), Some(0));
        assert_eq!(next_matching_turn(&rows, "hello", Some(0)), Some(2));
        assert_eq!(next_matching_turn(&rows, "hello", Some(2)), Some(0));
        assert_eq!(next_matching_turn(&rows, "", None), None);
        assert_eq!(next_matching_turn(&rows, &"x".repeat(201), None), None);
        assert_eq!(next_matching_turn(&rows, "missing", None), None);
        assert_eq!(next_matching_turn(&vec![serde_json::Value::Null; 10_001], "x", None), None);
    }
}
