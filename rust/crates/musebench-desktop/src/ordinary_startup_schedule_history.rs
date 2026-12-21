use super::*;
use musebench_platform::ordinary_profile::SavedScheduleHistory;

#[derive(Deserialize)]
struct ScheduleTranscript { messages: Vec<ScheduleMessage>, before: Option<String> }
#[derive(Deserialize)]
struct ScheduleMessage { role: String, text: String }

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum RunFilter {
    #[default]
    All,
    WithChat,
    PendingReceipt,
    Status(&'static str),
}

const RUN_FILTERS: &[(RunFilter, &str)] = &[
    (RunFilter::All, "All"),
    (RunFilter::WithChat, "With chat"),
    (RunFilter::PendingReceipt, "Pending receipts"),
    (RunFilter::Status("completed"), "Completed"),
    (RunFilter::Status("failed"), "Failed"),
    (RunFilter::Status("stopped"), "Stopped"),
    (RunFilter::Status("uncertain"), "Outcome unknown"),
    (RunFilter::Status("timed-out"), "Time limit reached"),
    (RunFilter::Status("skipped"), "Skipped"),
];

impl RunFilter {
    fn key(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::WithChat => "chat",
            Self::PendingReceipt => "pending-receipts",
            Self::Status(status) => status,
        }
    }
    // Chat reads and receipt recovery address the verified history by its original index.
    fn indices(self, history: &SavedScheduleHistory) -> Vec<usize> {
        history.outcomes.iter().enumerate().filter_map(|(index, run)| {
            let matches = match self {
                Self::All => true,
                Self::WithChat => run.has_chat,
                Self::PendingReceipt => run.pending_receipt == Some(true),
                Self::Status(status) => run.status == status,
            };
            matches.then_some(index)
        }).collect()
    }
}

#[derive(Default)]
pub(super) struct Details {
    save_index: usize,
    history: Option<SavedScheduleHistory>,
    filter: RunFilter,
    run: usize,
    chat: Option<ScheduleTranscript>,
    chat_is_outstanding: bool,
}

pub(super) fn next_occurrence(
    due: chrono::DateTime<chrono::Local>,
    minutes: u32,
    now: chrono::DateTime<chrono::Local>,
) -> Option<chrono::DateTime<chrono::Local>> {
    if minutes == 0 {
        return None;
    }
    let interval = i64::from(minutes) * 60_000;
    let elapsed = now
        .timestamp_millis()
        .checked_sub(due.timestamp_millis())?
        .max(0);
    let step = (elapsed / interval).checked_add(1)?.checked_mul(interval)?;
    due.checked_add_signed(chrono::TimeDelta::try_milliseconds(step)?)
}
pub(super) fn overdue_note(due: &str, minutes: u32, enabled: bool) -> Option<String> {
    let due = local(due)?;
    let now = chrono::Local::now();
    if due > now {
        return None;
    }
    if enabled {
        return Some(if (now - due).num_milliseconds() <= 60_000 {
            "This occurrence can still run if the local timer resumes within one minute of its due time."
        } else {
            "When the local timer resumes, this missed occurrence will be recorded as skipped."
        }.into());
    }
    if minutes == 0 {
        return Some(
            "This one-time schedule needs a new future start time before it can be enabled.".into(),
        );
    }
    let next = next_occurrence(due, minutes, now)?;
    Some(format!(
        "Next interval after now: {}.",
        next.format("%Y-%m-%d %H:%M %:z")
    ))
}

impl OrdinaryStartupView {
    fn recover_schedule_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.schedule_runtime.present()
            || self.schedule_pane.selection != self.selected
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        let pane = &mut self.schedule_pane;
        let index = pane.index;
        let outcome = pane.details.run;
        let eligible = pane.details.save_index == index
            && pane
                .details
                .history
                .as_ref()
                .and_then(|h| h.outcomes.get(outcome))
                .is_some_and(|run| run.status == "uncertain" && run.has_chat && run.pending_receipt == Some(true))
            && pane
                .page
                .as_ref()
                .and_then(|p| p.rows().get(index))
                .is_some_and(|row| !row.interrupted);
        if !eligible {
            return;
        }
        let Some(page) = pane.page.take() else {
            return;
        };
        let token = pane.token.clone();
        let profile = self.saved.profile.clone();
        let current = page.rows().get(index).map(|row| row.id().to_owned());
        pane.pending = true;
        pane.status = "Recording the unconfirmed chat receipt…".into();
        let job = cx.background_executor().spawn(async move {
            page.recover_uncertain_chat(index, outcome, Instant::now() + READ_BUDGET)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if Arc::ptr_eq(&profile, &this.saved.profile)
                    && matches!(&result, Err(ColdComposerError::Unknown)) {
                    this.schedule_runtime.require_reopen("The receipt update could not be confirmed. Close and reopen this workspace to review it.");
                }
                if !Arc::ptr_eq(&token, &this.schedule_pane.token)
                    || !Arc::ptr_eq(&profile, &this.saved.profile) { cx.notify(); return; }
                this.schedule_pane.pending = false;
                if this.schedule_pane.selection != this.selected
                    || this.selected != this.saved.sidebar.active {
                    cx.notify();
                    return;
                }
                match result {
                    Ok(()) => {
                        this.status = "Unconfirmed chat receipt recorded without replay.".into();
                        this.reload_schedule(None, current, window, cx);
                    }
                    Err(ColdComposerError::Unknown) => {
                        let message = "The receipt update could not be confirmed. Close and reopen this workspace to review it.";
                        this.schedule_runtime.require_reopen(message);
                        this.schedule_pane.status = message.into();
                    }
                    Err(_) => this.schedule_pane.status = "The selected schedule or receipt changed. Refresh to review it again.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn read_outcomes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.schedule_pane.selection != self.selected || self.selected != self.saved.sidebar.active {
            return;
        }
        let Some(page) = self.schedule_pane.page.clone() else {
            return;
        };
        let index = self.schedule_pane.index;
        let owner = page.clone();
        let token = self.schedule_pane.token.clone();
        let profile = self.saved.profile.clone();
        self.schedule_pane.details = Details::default();
        self.schedule_pane.pending = true;
        let read = cx
            .background_executor()
            .spawn(async move { page.history(index, Instant::now() + READ_BUDGET) });
        cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if !Arc::ptr_eq(&token, &this.schedule_pane.token)
                    || !Arc::ptr_eq(&profile, &this.saved.profile) { return; }
                let pane = &mut this.schedule_pane;
                pane.pending = false;
                if pane.selection == this.selected && this.selected == this.saved.sidebar.active
                    && pane.page.as_ref().is_some_and(|current| Arc::ptr_eq(current, &owner))
                    && pane.index == index {
                    match result {
                        Ok(history) => {
                            pane.details = Details {
                                save_index: index,
                                history: Some(history),
                                ..Default::default()
                            };
                            pane.status.clear();
                        }
                        Err(_) => {
                            pane.status =
                                "The schedule changed. Refresh to read its history.".into()
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    fn read_run_chat(&mut self, outstanding: bool, older: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.schedule_pane.selection != self.selected || self.selected != self.saved.sidebar.active {
            return;
        }
        let pane = &mut self.schedule_pane;
        let Some(owner) = pane.page.clone() else {
            return;
        };
        let index = pane.index;
        let run = pane.details.run;
        if outstanding && owner.rows().get(index).is_none_or(|row| !row.interrupted
            || self.schedule_runtime.timer_for(row.id()).is_some_and(|timer| timer.running())) {
            return;
        }
        if pane.details.save_index != index
            || !pane
                .details
                .history
                .as_ref()
                .and_then(|h| if outstanding { h.outstanding.as_ref() } else { h.outcomes.get(run) })
                .is_some_and(|r| r.has_chat)
        {
            return;
        }
        let before = if older {
            if pane.details.chat_is_outstanding != outstanding { return; }
            let Some(id) = pane.details.chat.as_ref().and_then(|c| c.before.clone()) else {
                return;
            };
            Some(id)
        } else {
            None
        };
        pane.pending = true;
        let reader = owner.clone();
        let token = pane.token.clone();
        let profile = self.saved.profile.clone();
        let read = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + READ_BUDGET;
            let raw = if outstanding {
                reader.outstanding_chat(index, before.as_deref(), deadline)
            } else {
                reader.chat(index, run, before.as_deref(), deadline)
            }.ok()?;
            serde_json::from_value::<ScheduleTranscript>(raw).ok()
        });
        cx.spawn_in(window, async move |this, cx| {
            let page = read.await;
            let _ = this.update_in(cx, |this, _, cx| {
                if !Arc::ptr_eq(&token, &this.schedule_pane.token)
                    || !Arc::ptr_eq(&profile, &this.saved.profile) { return; }
                let pane = &mut this.schedule_pane;
                pane.pending = false;
                if pane.selection == this.selected && this.selected == this.saved.sidebar.active
                    && pane.page.as_ref().is_some_and(|current| Arc::ptr_eq(current, &owner))
                    && pane.index == index && pane.details.run == run
                {
                    pane.details.chat_is_outstanding = outstanding;
                    pane.details.chat = page;
                    pane.status = if pane.details.chat.is_none() {
                        "The saved chat could not be verified. Refresh the schedule."
                    } else {
                        ""
                    }
                    .into();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn select_schedule_outcome(
        &mut self,
        filter: RunFilter,
        target: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.schedule_pane.selection != self.selected
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        let pane = &mut self.schedule_pane;
        if pane.index != pane.details.save_index || pane.page.is_none() {
            return;
        }
        let Some(history) = &pane.details.history else {
            return;
        };
        let indices = filter.indices(history);
        let index = match target {
            Some(i) if indices.contains(&i) => i,
            Some(_) => return,
            None if indices.contains(&pane.details.run) => pane.details.run,
            None => match indices.first() {
                Some(i) => *i,
                None => return,
            },
        };
        if pane.details.run != index {
            pane.details.chat = None;
        }
        pane.details.run = index;
        pane.details.filter = filter;
        pane.confirm_remove = false;
        cx.notify();
    }
    pub(super) fn render_schedule_outcomes(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let pane = &self.schedule_pane;
        let mut panel = div().flex().flex_col().gap_1();
        let Some(history) = pane
            .details
            .history
            .as_ref()
            .filter(|_| pane.index == pane.details.save_index)
        else {
            return panel.child(
                Button::new("ordinary.schedules.history")
                    .label("Review run history")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| this.read_outcomes(w, cx)),
                    ),
            );
        };
        panel = panel.child(
            Button::new("ordinary.schedules.hide-history")
                .label("Hide run history")
                .on_activate(
                    busy,
                    cx.listener(|this, _, _, cx| {
                        this.schedule_pane.details = Details::default();
                        cx.notify();
                    }),
                ),
        );
        if let Some(active) = &history.outstanding {
            let live = pane.page.as_ref().and_then(|p| p.rows().get(pane.index))
                .and_then(|row| self.schedule_runtime.timer_for(row.id())).is_some_and(|timer| timer.running());
            let status = overview::status_label(&active.status);
            let due = active.due.as_deref().map(|d| format!(" · due {}", when(d))).unwrap_or_default();
            panel = panel.child(schedule_text("ordinary.schedules.history.outstanding",
                format!("Last saved state · {status}{due}")));
            if let (Some(run), Some(chat)) = (&active.occurrence, &active.chat_id) {
                panel = panel.child(format!("Interrupted occurrence {run} · Chat {chat}"));
            }
            if let Some(reason) = &active.reason { panel = panel.child(reason.clone()); }
            if live {
                panel = panel.child("The current run is still active in this window.");
            } else {
                panel = panel.child("The outcome is unconfirmed. Reading saved messages leaves the run unchanged.");
                if active.has_chat {
                    panel = panel.child(Button::new("ordinary.schedules.interrupted.read")
                        .label("Read interrupted chat")
                        .on_activate(busy, cx.listener(|this, _, w, cx| this.read_run_chat(true, false, w, cx))));
                    if let Some(chat) = pane.details.chat.as_ref().filter(|_| pane.details.chat_is_outstanding) {
                        panel = panel.child(self.schedule_transcript(chat, true, busy, cx));
                    }
                } else {
                    panel = panel.child("No linked chat could be verified for this interrupted run.");
                }
            }
        }
        if history.truncated {
            panel = panel.child("Latest 30 outcomes");
        }
        let idx = pane.details.run;
        let total = history.outcomes.len();
        let Some(run) = history.outcomes.get(idx) else {
            return panel.child("No settled runs.");
        };
        let filter = pane.details.filter;
        let indices = filter.indices(history);
        let Some(position) = indices.iter().position(|candidate| *candidate == idx) else {
            return panel.child("Refresh the schedule to review this run.");
        };
        let status = overview::status_label(&run.status);
        let mut controls = div().flex().flex_wrap().gap_1();
        for &(choice, label) in RUN_FILTERS {
            let count = choice.indices(history).len();
            if count == 0 {
                continue;
            }
            controls = controls.child(
                Button::new(SharedString::from(format!("ordinary.schedules.filter.{}", choice.key())))
                    .label(format!("{label} ({count})"))
                    .on_activate(busy || filter == choice, cx.listener(move |this, _, _, cx| {
                        this.select_schedule_outcome(choice, None, cx)
                    })),
            );
        }
        if total > 1 || run.pending_receipt == Some(true) {
            panel = panel.child(controls);
        }
        let mut summary = format!("Run {} of {total} · {status}", idx + 1);
        if filter != RunFilter::All {
            summary.push_str(&format!(" · Match {} of {}", position + 1, indices.len()));
        }
        panel = panel.child(schedule_text("ordinary.schedules.history.outcome", summary));
        if let Some(d) = &run.due {
            panel = panel.child(format!("Scheduled for {}", when(d)));
        }
        if let Some(d) = &run.ended {
            panel = panel.child(format!("Ended {}", when(d)));
        }
        if let Some(reason) = &run.reason {
            panel = panel.child(reason.clone());
        }
        let mut buttons = div().flex().flex_wrap().gap_2();
        for (id, label, to) in [
            ("newer", "Newer run", position.checked_sub(1).and_then(|p| indices.get(p)).copied()),
            ("older", "Older run", indices.get(position + 1).copied()),
        ] {
            buttons = buttons.child(
                Button::new(SharedString::from(format!(
                    "ordinary.schedules.outcome.{id}"
                )))
                .label(label)
                .on_activate(
                    busy || to.is_none(),
                    cx.listener(move |this, _, _, cx| {
                        if let Some(i) = to {
                            this.select_schedule_outcome(filter, Some(i), cx);
                        }
                    }),
                ),
            );
        }
        if run.has_chat {
            buttons = buttons.child(
                Button::new("ordinary.schedules.read-chat")
                    .label(if pane.details.chat.is_some() && !pane.details.chat_is_outstanding {
                        "Latest scheduled messages"
                    } else {
                        "Read scheduled chat"
                    })
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| this.read_run_chat(false, false, w, cx)),
                    ),
            );
        }
        panel = panel.child(buttons);
        if run.status == "uncertain" {
            if let (Some(occurrence), Some(chat)) = (&run.occurrence, &run.chat_id) {
                panel = panel.child(format!("Occurrence {occurrence} · Chat {chat}"));
            }
            panel = panel.child(match run.pending_receipt {
                Some(true) => "Pending decision · Read the chat, then record the interruption or leave it pending.",
                Some(false) => "Receipt already settled. No replay is needed.",
                None => "No matching native receipt could be verified. No replay is available.",
            });
        }
        if run.status == "uncertain"
            && run.pending_receipt == Some(true) && run.has_chat
            && pane
                .page
                .as_ref()
                .and_then(|p| p.rows().get(pane.index))
                .is_some_and(|row| !row.interrupted)
        {
            let reviewed = pane.page.clone();
            let schedule_index = pane.index;
            let occurrence = run.occurrence.clone();
            panel = panel
                .child(
                    "Review records this chat receipt as unconfirmed without replaying the run.",
                )
                .child(
                    Button::new("ordinary.schedules.recover-chat")
                        .label("Review interrupted chat receipt")
                        .on_activate(
                            busy || self.schedule_runtime.present(),
                            cx.listener(move |this, _, w, cx| {
                                let current = &this.schedule_pane;
                                if current.index != schedule_index || current.details.run != idx
                                    || !reviewed.as_ref().zip(current.page.as_ref()).is_some_and(|(a,b)| Arc::ptr_eq(a,b))
                                    || current.details.history.as_ref().and_then(|h| h.outcomes.get(idx))
                                        .is_none_or(|r| r.occurrence != occurrence) { return; }
                                this.recover_schedule_chat(w, cx);
                            }),
                        ),
                );
        }
        if let Some(chat) = pane.details.chat.as_ref().filter(|_| !pane.details.chat_is_outstanding) {
            panel = panel.child(self.schedule_transcript(chat, false, busy, cx));
        }
        panel
    }

    fn schedule_transcript(
        &self,
        chat: &ScheduleTranscript,
        outstanding: bool,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut transcript = div()
            .id("ordinary.schedules.transcript")
            .role(Role::Group)
            .aria_label("Scheduled chat transcript")
            .max_h(px(280.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        if chat.before.is_some() {
            transcript = transcript.child(
                Button::new("ordinary.schedules.older-messages")
                    .label("Older scheduled messages")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, w, cx| this.read_run_chat(outstanding, true, w, cx)),
                    ),
            );
        }
        if chat.messages.is_empty() {
            transcript = transcript.child("No saved messages.");
        }
        for m in &chat.messages {
            transcript = transcript.child(format!("{} · {}", m.role, m.text));
        }
        transcript.into_any_element()
    }
}
