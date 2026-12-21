use super::*;
use chrono::{DateTime, Datelike, Local, LocalResult, NaiveDateTime, TimeZone, Utc};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use musebench_core::schedules_protocol::{RunOptions, ScheduleSpec, valid_schedule_spec};

const REASONING: &[&str] = &[
    "none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra",
];
const APPROVAL: &[&str] = &["ask", "auto", "never"];
const BUDGET: &[&str] = &["standard", "extended", "deep"];
const INTERVALS: &[(u32, &str)] = &[
    (0, "Once"),
    (15, "15 minutes"),
    (60, "1 hour"),
    (360, "6 hours"),
    (1440, "24 hours"),
    (10080, "7 days"),
];
const DATES_PER_PAGE: u32 = 5;

#[derive(Clone, Copy)]
enum TimeShortcut {
    InOneHour,
    NextInterval,
    Repeat(u32),
}

struct Timing {
    start: DateTime<Local>,
    minutes: u32,
    max_runs: u32,
}

impl Timing {
    fn remaining_dates_fit(&self, used: u64) -> bool {
        let remaining = u64::from(self.max_runs).saturating_sub(used) as u32;
        let last = if self.minutes == 0 { 0 } else { remaining.saturating_sub(1) };
        remaining == 0 || self.occurrence(last).is_some()
    }

    fn occurrence(&self, index: u32) -> Option<DateTime<Local>> {
        let minutes = i64::from(index) * i64::from(self.minutes);
        self.start
            .checked_add_signed(chrono::TimeDelta::try_minutes(minutes)?)
            .filter(|date| date.with_timezone(&Utc).year() <= 9999)
    }
}

pub(super) struct Editor {
    index: Option<usize>,
    title: Entity<InputState>,
    prompt: Entity<TextareaState>,
    start: Entity<InputState>,
    interval: Entity<InputState>,
    attempts: Entity<InputState>,
    model: Entity<InputState>,
    initial_start_text: String,
    initial_start_at: Option<String>,
    preview_page: u32,
    reasoning: String,
    approval: String,
    budget: String,
    full_access: bool,
    review: Option<ScheduleSpec>,
    discard: bool,
    message: String,
    _edits: Vec<Subscription>,
}
fn js_trim(value: &str) -> &str {
    value.trim_matches(|c: char| c == '\u{feff}' || (c != '\u{85}' && c.is_whitespace()))
}
fn local_time(value: &str) -> Option<chrono::DateTime<Local>> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|v| v.with_timezone(&Local))
}
fn local_input(value: &str) -> Option<String> {
    Some(local_time(value)?.format("%Y-%m-%d %H:%M:%S").to_string())
}
fn parse_start(
    input: &str,
    initial_text: &str,
    initial_at: Option<&str>,
) -> Result<DateTime<Local>, &'static str> {
    if input == initial_text {
        if let Some(original) = initial_at {
            return local_time(original).ok_or("Choose a valid local date and time.");
        }
    }
    let text = input.trim();
    let local = NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M"))
        .map_err(|_| "Use YYYY-MM-DD HH:MM in this computer’s time zone.")?;
    if !(1..=9999).contains(&local.year()) || local.and_utc().timestamp_subsec_millis() >= 1000 {
        return Err("Choose a valid local date and time.");
    }
    match Local.from_local_datetime(&local) {
        LocalResult::Single(value) => Ok(value),
        LocalResult::Ambiguous(_, _) => Err("That local time occurs twice. Choose a different time."),
        LocalResult::None => Err("That local time does not exist. Choose a different time."),
    }
}
fn as_utc(value: DateTime<Local>) -> String {
    value
        .with_timezone(&Utc)
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}
impl Editor {
    fn changed(&mut self) {
        self.preview_page = 0;
        self.review = None;
        self.discard = false;
        self.message.clear();
    }
    fn composing(&self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        [&self.title, &self.start, &self.interval, &self.attempts, &self.model]
            .into_iter()
            .any(|i| i.update(cx, |v, cx| v.marked_text_range(window, cx).is_some()))
            || self.prompt.update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
    }
    fn start_time(&self, cx: &App) -> Result<DateTime<Local>, &'static str> {
        parse_start(
            &self.start.read(cx).value(),
            &self.initial_start_text,
            self.initial_start_at.as_deref(),
        )
    }
    fn minutes(&self, cx: &App) -> Result<u32, &'static str> {
        self.interval.read(cx).value().trim().parse::<u32>().ok()
            .filter(|v| *v == 0 || (15..=43_200).contains(v))
            .ok_or("Enter 0, or 15 to 43,200 minutes.")
    }
    // Reading the dates never requires a completed prompt or requests a grant.
    // Review and save use the same timing validation as the live preview.
    fn timing(&self, cx: &App) -> Result<Timing, &'static str> {
        let start = self.start_time(cx)?;
        if start <= Local::now() {
            return Err("Choose a future first run time.");
        }
        if start.with_timezone(&Utc).year() > 9999 {
            return Err("Choose an earlier first run time.");
        }
        let minutes = self.minutes(cx)?;
        let max_runs = self.attempts.read(cx).value().trim().parse::<u32>().ok()
            .filter(|v| (1..=100).contains(v))
            .ok_or("Enter 1 to 100 maximum attempts.")?;
        Ok(Timing { start, minutes, max_runs })
    }
    fn next_future_interval(&self, cx: &App) -> Option<DateTime<Local>> {
        let start = self.start_time(cx).ok()?;
        let now = Local::now();
        if start > now {
            return None;
        }
        history::next_occurrence(start, self.minutes(cx).ok()?, now)
    }
}
fn rotate(value: &str, options: &[&str]) -> String {
    let index = options.iter().position(|v| *v == value).unwrap_or(0);
    options[(index + 1) % options.len()].to_owned()
}
impl super::Pane {
    pub(in crate::ordinary_startup_view) fn editor_active(&self) -> bool {
        self.editor.is_some()
    }
}
impl OrdinaryStartupView {
    pub(super) fn open_schedule_editor(
        &mut self,
        index: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.schedule_runtime.present()
            || self.schedule_pane.editor.is_some()
            || self.schedule_pane.selection != self.selected
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        let Some(page) = self.schedule_pane.page.as_ref() else {
            return;
        };
        let existing = match index {
            Some(i) => match page.spec(i) {
                Some(spec) => Some(spec.clone()),
                None => {
                    self.schedule_pane.status = "This schedule cannot be edited safely.".into();
                    cx.notify();
                    return;
                }
            },
            None => None,
        };
        let initial = existing.as_ref().map(|s| s.start_at.clone());
        let time = match initial.as_deref() {
            Some(value) => match local_input(value) {
                Some(v) => v,
                None => {
                    self.schedule_pane.status =
                        "The saved time cannot be represented in this time zone.".into();
                    cx.notify();
                    return;
                }
            },
            None => (Local::now() + chrono::Duration::minutes(20))
                .format("%Y-%m-%d %H:%M:%S")
                .to_string(),
        };
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Schedule title")
                .validate(|s, _| s.encode_utf16().count() <= 100)
        });
        let prompt = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .placeholder("Prompt")
        });
        let start = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("YYYY-MM-DD HH:MM")
                .validate(|s, _| s.len() <= 64)
        });
        let interval = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("0 for once, or minutes")
                .validate(|s, _| s.len() <= 5)
        });
        let attempts = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Maximum attempts")
                .validate(|s, _| s.len() <= 3)
        });
        let model = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Optional model")
                .validate(|s, _| s.len() <= 200)
        });
        for (input, value) in [
            (
                &title,
                existing
                    .as_ref()
                    .map_or("", |s| s.title.as_str())
                    .to_owned(),
            ),
            (&start, time.clone()),
            (
                &interval,
                existing
                    .as_ref()
                    .map_or(0, |s| s.interval_minutes)
                    .to_string(),
            ),
            (
                &attempts,
                existing.as_ref().map_or(1, |s| s.max_runs).to_string(),
            ),
            (
                &model,
                existing
                    .as_ref()
                    .and_then(|s| s.run_options.model.clone())
                    .unwrap_or_default(),
            ),
        ] {
            input.update(cx, |v, cx| v.set_value(value, window, cx));
        }
        prompt.update(cx, |v, cx| {
            v.set_value(
                existing
                    .as_ref()
                    .map_or("", |s| s.prompt.as_str())
                    .to_owned(),
                window,
                cx,
            )
        });
        let mut edits: Vec<Subscription> = [&title, &start, &interval, &attempts, &model]
            .into_iter()
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event, _, cx| {
                    if matches!(event, InputEvent::Change) {
                        if let Some(editor) = this.schedule_pane.editor.as_mut() {
                            editor.changed();
                        }
                        cx.notify();
                    }
                })
            })
            .collect();
        edits.push(cx.subscribe_in(&prompt, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(editor) = this.schedule_pane.editor.as_mut() {
                    editor.changed();
                }
                cx.notify();
            }
        }));
        let options = existing
            .as_ref()
            .map(|s| s.run_options.clone())
            .unwrap_or(RunOptions {
                reasoning: "medium".into(),
                approval: "ask".into(),
                budget: "standard".into(),
                model: None,
            });
        self.schedule_runtime.cancel_review();
        self.schedule_pane.confirm_remove = false;
        self.schedule_pane.editor = Some(Editor {
            index,
            title,
            prompt,
            start,
            interval,
            attempts,
            model,
            initial_start_text: time,
            initial_start_at: initial,
            preview_page: 0,
            reasoning: options.reasoning,
            approval: options.approval,
            budget: options.budget,
            full_access: existing.as_ref().is_some_and(|s| s.full_access),
            review: None,
            discard: false,
            message: String::new(),
            _edits: edits,
        });
        cx.notify();
    }
    fn apply_time_shortcut(
        &mut self,
        shortcut: TimeShortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || self.schedule_runtime.present()
            || self.schedule_pane.selection != self.selected
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        let Some(editor) = self.schedule_pane.editor.as_mut() else {
            return;
        };
        if editor.composing(window, cx) {
            editor.message = "Finish composing text before changing the timing.".into();
            cx.notify();
            return;
        }
        match shortcut {
            TimeShortcut::Repeat(minutes) => {
                editor.interval.update(cx, |v, cx| v.set_value(minutes.to_string(), window, cx));
            }
            TimeShortcut::InOneHour | TimeShortcut::NextInterval => {
                let date = if matches!(shortcut, TimeShortcut::InOneHour) {
                    Local::now().checked_add_signed(chrono::Duration::hours(1))
                } else {
                    editor.next_future_interval(cx)
                };
                let Some(date) = date else {
                    return;
                };
                // Preserve the precise instant even when the local clock repeats an hour.
                let text = date.format("%Y-%m-%d %H:%M:%S").to_string();
                editor.initial_start_at = Some(as_utc(date));
                editor.initial_start_text = text.clone();
                editor.start.update(cx, |v, cx| v.set_value(text, window, cx));
            }
        }
        editor.changed();
        cx.notify();
    }
    fn schedule_editor_spec(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<ScheduleSpec, &'static str> {
        let editor = self
            .schedule_pane
            .editor
            .as_ref()
            .ok_or("Open the schedule editor first.")?;
        if editor.composing(window, cx) {
            return Err("Finish composing text before reviewing.");
        }
        let page = self
            .schedule_pane
            .page
            .as_ref()
            .ok_or("Reload schedules before saving.")?;
        let timing = editor.timing(cx)?;
        let used = match editor.index {
            Some(index) => page.rows().get(index).ok_or("Reload this schedule before saving.")?.attempts,
            None => 0,
        };
        if !timing.remaining_dates_fit(used) {
            return Err("A repeat falls beyond the supported calendar. Choose an earlier time or fewer attempts.");
        }
        let model = js_trim(&editor.model.read(cx).value()).to_owned();
        let spec = ScheduleSpec {
            title: js_trim(&editor.title.read(cx).value()).to_owned(),
            project_id: page.project_id().to_owned(),
            prompt: js_trim(&editor.prompt.read(cx).value()).to_owned(),
            start_at: as_utc(timing.start),
            interval_minutes: timing.minutes,
            max_runs: timing.max_runs,
            run_options: RunOptions {
                reasoning: editor.reasoning.clone(),
                approval: editor.approval.clone(),
                budget: editor.budget.clone(),
                model: (!model.is_empty()).then_some(model),
            },
            full_access: editor.full_access,
        };
        if !valid_schedule_spec(&spec) {
            return Err("Check the title, prompt, interval, attempts, and optional model.");
        }
        Ok(spec)
    }
    fn review_schedule_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.schedule_pane.pending {
            return;
        }
        let result = self.schedule_editor_spec(window, cx);
        if let Some(editor) = self.schedule_pane.editor.as_mut() {
            match result {
                Ok(spec) => {
                    editor.review = Some(spec);
                    editor.message.clear();
                }
                Err(message) => {
                    editor.review = None;
                    editor.message = message.into();
                }
            }
        }
        cx.notify();
    }
    fn save_schedule_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.schedule_pane.pending
            || self.schedule_pane.selection != self.selected
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        let spec = match self.schedule_editor_spec(window, cx) {
            Ok(spec) => spec,
            Err(message) => {
                if let Some(editor) = self.schedule_pane.editor.as_mut() {
                    editor.review = None;
                    editor.message = message.into();
                }
                cx.notify();
                return;
            }
        };
        let Some(editor) = self.schedule_pane.editor.as_ref() else {
            return;
        };
        if editor
            .review
            .as_ref()
            .and_then(|v| serde_json::to_value(v).ok())
            != serde_json::to_value(&spec).ok()
        {
            return;
        }
        let index = editor.index;
        let Some(page) = self.schedule_pane.page.as_ref().cloned() else {
            return;
        };
        let token = self.schedule_pane.token.clone();
        let profile = self.saved.profile.clone();
        self.schedule_pane.pending = true;
        let save = cx
            .background_executor()
            .spawn(async move { page.save_for_review(index, &spec, Instant::now() + READ_BUDGET) });
        cx.spawn_in(window,async move|this,cx|{let result=save.await;let _=this.update_in(cx,|this,w,cx|{
            if Arc::ptr_eq(&profile, &this.saved.profile) && matches!(&result, Err(ColdComposerError::Unknown)) {
                this.schedule_runtime.require_reopen("The schedule save could not be confirmed. Close and reopen this workspace before making another change.");
            }
            if !Arc::ptr_eq(&token, &this.schedule_pane.token) || !Arc::ptr_eq(&profile, &this.saved.profile) { cx.notify(); return; }
            this.schedule_pane.pending=false;
            if this.schedule_pane.selection != this.selected || this.selected != this.saved.sidebar.active {
                if let Some(editor)=this.schedule_pane.editor.as_mut(){editor.review=None;editor.message="The selected chat changed. Copy this draft and reopen schedules before retrying.".into();}
                cx.notify(); return;
            }
            match result{
                Ok(saved)=>{
                    this.schedule_pane.editor=None;
                    this.status="Schedule saved paused.".into();
                    this.load_schedules_for_review(Some(saved),w,cx);
                },
                Err(ColdComposerError::Unknown)=>{if let Some(editor)=this.schedule_pane.editor.as_mut(){editor.review=None;editor.message="Save could not be confirmed. Copy this draft, then close and reopen the workspace before retrying.".into();}},
                Err(_)=>{if let Some(editor)=this.schedule_pane.editor.as_mut(){editor.review=None;editor.message="Schedule or project changed. Copy this draft, cancel editing, and reload before retrying.".into();}},
            }cx.notify();});}).detach();
        cx.notify();
    }
    fn schedule_date_preview(&self, editor: &Editor, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut preview = div().flex().flex_col().gap_1();
        let timing = match editor.timing(cx) {
            Ok(timing) => timing,
            Err(reason) => return preview.child(schedule_text("ordinary.schedules.dates.invalid", reason)),
        };
        let used = match editor.index {
            Some(index) => {
                let Some(row) = self.schedule_pane.page.as_ref().and_then(|p| p.rows().get(index)) else {
                    return preview.child("Reload this schedule to preview dates.");
                };
                row.attempts
            }
            None => 0,
        };
        if used > 0 {
            preview = preview.child(format!("{used} already used. Saving keeps this attempt count."));
        }
        let remaining = u64::from(timing.max_runs).saturating_sub(used) as u32;
        if remaining == 0 {
            return preview.child(schedule_text(
                "ordinary.schedules.dates.exhausted",
                "No attempts left. Increase the total to allow another run after saving.",
            ));
        }
        let count = if timing.minutes == 0 { 1 } else { remaining };
        let last_page = (count - 1) / DATES_PER_PAGE;
        let page = editor.preview_page.min(last_page);
        let first = page * DATES_PER_PAGE;
        let end = (first + DATES_PER_PAGE).min(count);
        let mut dates = Vec::new();
        for index in first..end {
            let Some(due) = timing.occurrence(index) else {
                return preview.child("This repeat falls beyond the supported calendar.");
            };
            let at = due.format("%a %Y-%m-%d %H:%M:%S%.f %:z");
            let attempt = used + u64::from(index) + 1;
            dates.push(format!("Attempt {attempt} · {at}"));
        }
        let title = if timing.minutes == 0 {
            "One date if enabled".to_owned()
        } else {
            format!("Dates if enabled · {}–{end} of {count}", first + 1)
        };
        preview = preview
            .child(schedule_text("ordinary.schedules.dates.title", title))
            .child(schedule_text("ordinary.schedules.dates.list", dates.join("\n")));
        if timing.minutes > 0 {
            preview = preview.child("Missed dates can be skipped. The local hour may change when the clocks shift.");
        }
        if last_page > 0 {
            let mut controls = div().flex().flex_wrap().gap_1();
            for (id, label, target) in [
                ("first", "First dates", 0),
                ("previous", "Earlier", page.saturating_sub(1)),
                ("next", "Later", (page + 1).min(last_page)),
                ("last", "Last dates", last_page),
            ] {
                if last_page <= 1 && matches!(id, "first" | "last") {
                    continue;
                }
                controls = controls.child(
                    Button::new(SharedString::from(format!("ordinary.schedules.dates.{id}")))
                        .label(label)
                        .on_activate(busy || page == target, cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = this.schedule_pane.editor.as_mut() {
                                editor.preview_page = target;
                            }
                            cx.notify();
                        })),
                );
            }
            preview = preview.child(controls);
        }
        preview
    }
    pub(super) fn schedule_editor_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let Some(editor) = &self.schedule_pane.editor else {
            return div();
        };
        let timezone = self
            .schedule_pane
            .page
            .as_ref()
            .and_then(|p| p.timezone.as_deref())
            .unwrap_or("this computer’s local time zone");
        let template = self.schedule_pane.page.as_ref().is_some_and(|page| {
            editor.index.and_then(|index| page.rows().get(index)).is_some_and(|row| row.template)
        });
        let mut start_actions = div().flex().flex_wrap().gap_1().child(
            Button::new("ordinary.schedules.editor.hour")
                .label("In one hour")
                .on_activate(busy, cx.listener(|this, _, w, cx| {
                    this.apply_time_shortcut(TimeShortcut::InOneHour, w, cx)
                })),
        );
        if editor.next_future_interval(cx).is_some() {
            start_actions = start_actions.child(
                Button::new("ordinary.schedules.editor.next-interval")
                    .label("Move to next future interval")
                    .on_activate(busy, cx.listener(|this, _, w, cx| {
                        this.apply_time_shortcut(TimeShortcut::NextInterval, w, cx)
                    })),
            );
        }
        let selected = editor.minutes(cx).ok();
        let mut presets = div().flex().flex_wrap().gap_1();
        for &(minutes, label) in INTERVALS {
            presets = presets.child(
                Button::new(SharedString::from(format!("ordinary.schedules.editor.repeat.{minutes}")))
                    .label(label)
                    .on_activate(busy || selected == Some(minutes), cx.listener(move |this, _, w, cx| {
                        this.apply_time_shortcut(TimeShortcut::Repeat(minutes), w, cx)
                    })),
            );
        }
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(if template {
                "Review imported schedule template"
            } else if editor.index.is_some() {
                "Edit scheduled chat"
            } else {
                "New scheduled chat"
            })
            .child(format!(
                "Time zone: {timezone}. New and edited schedules are saved paused."
            ))
            .child("First run uses local time. Repeated intervals are elapsed minutes.")
            .child("Title")
            .child(
                Input::new(&editor.title)
                    .aria_label("Schedule title")
                    .disabled(busy),
            )
            .child("Prompt")
            .child(
                Textarea::new(&editor.prompt)
                    .aria_label("Scheduled prompt")
                    .disabled(busy),
            )
            .child("First run (YYYY-MM-DD HH:MM)")
            .child(
                Input::new(&editor.start)
                    .aria_label("First local run time")
                    .disabled(busy),
            )
            .child(start_actions)
            .child("Repeat")
            .child(presets)
            .child("Interval in minutes (0 for once, otherwise 15–43,200)")
            .child(
                Input::new(&editor.interval)
                    .aria_label("Interval in minutes")
                    .disabled(busy),
            )
            .child("Maximum total attempts (1–100)")
            .child(
                Input::new(&editor.attempts)
                    .aria_label("Maximum attempts")
                    .disabled(busy),
            )
            .child(self.schedule_date_preview(editor, busy, cx))
            .child("Optional model")
            .child(
                Input::new(&editor.model)
                    .aria_label("Optional model")
                    .disabled(busy),
            );
        let budget = super::budget_label(&editor.budget);
        for (key, label, value) in [
            ("reasoning", "Reasoning", editor.reasoning.as_str()),
            ("approval", "Approval", editor.approval.as_str()),
            ("budget", "Budget", budget),
        ] {
            panel = panel.child(
                Button::new(SharedString::from(format!(
                    "ordinary.schedules.editor.{key}"
                )))
                .label(format!("{label}: {value}"))
                .on_activate(
                    busy,
                    cx.listener(move |this, _, _, cx| {
                        if let Some(e) = this.schedule_pane.editor.as_mut() {
                            match key {
                                "reasoning" => e.reasoning = rotate(&e.reasoning, REASONING),
                                "approval" => e.approval = rotate(&e.approval, APPROVAL),
                                _ => e.budget = rotate(&e.budget, BUDGET),
                            }
                            e.changed();
                        }
                        cx.notify();
                    }),
                ),
            );
        }
        panel = panel.child(
            Button::new("ordinary.schedules.editor.access")
                .label(if editor.full_access {
                    "Full access: On"
                } else {
                    "Full access: Off"
                })
                .on_activate(
                    busy,
                    cx.listener(|this, _, _, cx| {
                        if let Some(e) = this.schedule_pane.editor.as_mut() {
                            e.full_access = !e.full_access;
                            e.changed();
                        }
                        cx.notify();
                    }),
                ),
        );
        if editor.full_access {
            panel = panel.child("Full access turns off the shell sandbox. Approval prompts are a separate setting.");
        }
        if editor.full_access || editor.approval != "ask" {
            panel = panel.child("You can save this schedule paused. Enabling it in this window requires Ask approval and Full access off.");
        }
        if !editor.message.is_empty() {
            panel = panel.child(editor.message.clone());
        }
        if let Some(spec) = &editor.review {
            if let Some(page) = &self.schedule_pane.page {
                panel = panel.child(format!("Project folder: {}", page.project_root()));
            }
            if template {
                panel = panel.child("Saving binds this template to the recovered folder. It stays paused until you review and enable it separately.");
            }
            let when = local_time(&spec.start_at)
                .map(|v| v.format("%Y-%m-%d %H:%M:%S%.f %:z").to_string())
                .unwrap_or_else(|| spec.start_at.clone());
            let interval = if spec.interval_minutes == 0 {
                "once".to_owned()
            } else {
                format!("every {} minutes", spec.interval_minutes)
            };
            panel=panel.child(format!("Review: {} · first {} · {} · {} attempts · reasoning {} · approval {} · budget {} · model {} · full access {}. Saving pauses the schedule and stops future occurrences until it is enabled again.",spec.title,when,interval,spec.max_runs,spec.run_options.reasoning,spec.run_options.approval,spec.run_options.budget,spec.run_options.model.as_deref().unwrap_or("default"),if spec.full_access{"on"}else{"off"}))
                .child(format!("Prompt: {}",spec.prompt))
                .child(Button::new("ordinary.schedules.editor.confirm").label("Save paused schedule").on_activate(busy,cx.listener(|this,_,w,cx|this.save_schedule_editor(w,cx))));
        } else {
            panel = panel.child(
                Button::new("ordinary.schedules.editor.review")
                    .label("Review schedule")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| this.review_schedule_editor(w, cx)),
                    ),
            );
        }
        if editor.discard {
            panel = panel
                .child("Discard this unsaved schedule draft?")
                .child(
                    Button::new("ordinary.schedules.editor.discard.confirm")
                        .label("Discard draft")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.schedule_pane.editor = None;
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.schedules.editor.discard.keep")
                        .label("Keep editing")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                if let Some(e) = this.schedule_pane.editor.as_mut() {
                                    e.discard = false;
                                }
                                cx.notify();
                            }),
                        ),
                );
        } else {
            panel = panel.child(
                Button::new("ordinary.schedules.editor.discard")
                    .label("Cancel editing")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, _, cx| {
                            if let Some(e) = this.schedule_pane.editor.as_mut() {
                                e.discard = true;
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        panel
    }
}

#[cfg(test)]
mod schedule_timing_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn remaining_repeat_dates_must_fit_supported_calendar() {
        let start = chrono::DateTime::parse_from_rfc3339("9999-12-30T12:00:00Z")
            .unwrap().with_timezone(&Local);
        let timing = Timing { start, minutes: 2880, max_runs: 2 };
        assert!(!timing.remaining_dates_fit(0));
        assert!(timing.remaining_dates_fit(1));
        assert!(timing.remaining_dates_fit(2));
        let once = Timing { start, minutes: 0, max_runs: 2 };
        assert!(once.remaining_dates_fit(0));
    }
}
