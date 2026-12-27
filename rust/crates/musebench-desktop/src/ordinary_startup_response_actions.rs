use super::*;
use gpui_kit::component::Selectable;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::assets::IconName as ShellIcon;
use musebench_platform::ordinary_profile::{SavedAppearance, SavedCustomize, SavedReplyFeedback};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};

#[path = "ordinary_startup_reply_reading.rs"]
pub(super) mod reading;
#[path="ordinary_reply_comparison.rs"]
mod comparison;
#[path = "ordinary_startup_message_copy.rs"]
mod message_copy;
#[path = "ordinary_reply_schema.rs"]
mod schema;
pub(super) use message_copy::recall_prompt;

#[derive(Clone)]
pub(super) struct ReplyTarget {
    pub(super) message: String,
    pub(super) revision: String,
    pub(super) turn: Option<String>,
}
impl ReplyTarget {
    pub(super) fn matches(
        &self,
        profile: Arc<OrdinaryProfile>,
        task: &str,
        deadline: Instant,
    ) -> bool {
        OrdinaryWorker::read_bootstrap_history_part(
            profile,
            task,
            &self.message,
            &self.revision,
            0,
            deadline,
        )
        .ok()
        .flatten()
        .is_some_and(|row| {
            row["id"] == self.message
                && row["role"] == "assistant"
                && row["revision"] == self.revision
                && row["turnId"].as_str() == self.turn.as_deref()
        })
    }
}
#[derive(Clone, Copy)]
pub(super) enum Action {
    Copy,
    Quote,
    DraftSkill,
    ValidateSchema,
    Read,
    Like(bool),
}
struct Request {
    owner: Selection,
    generation: String,
    message: String,
    revision: String,
    reading: bool,
    cancel: Arc<AtomicBool>,
}
impl Drop for Request {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Release);
    }
}
// Keep identifiers only. Replacing the receipt cancels its one-shot timer.
struct CopyReceipt {
    owner: Selection,
    generation: String,
    message: String,
    revision: String,
    quote: bool,
    _expiry: Task<()>,
}

#[derive(Default)]
pub(super) struct ResponseActions {
    copied: Option<CopyReceipt>,
    expanded: Option<(Option<Selection>, String, String)>,
    request: Option<Request>,
    comparison:Option<comparison::Comparison>,
    comparison_job:Option<Arc<AtomicBool>>,
    pub(super) reader: Option<saved_history::Reader>,
    fork_points: std::cell::RefCell<Option<(Selection, u64, ForkPoints)>>,
}

enum ForkPoints {
    Checking,
    ReadFailed,
    Unavailable,
    Retained(std::collections::BTreeSet<String>),
}

impl ForkPoints {
    fn reason(&self, message: &str) -> Option<&'static str> {
        match self {
            Self::Checking => Some("Checking saved fork points…"),
            Self::ReadFailed => Some("Retry checking saved fork points"),
            Self::Unavailable => Some("Fork unavailable for this saved chat"),
            Self::Retained(ids) if !ids.contains(message) => Some("Outside saved fork history"),
            Self::Retained(_) => None,
        }
    }
}

impl OrdinaryStartupView {
    // One bounded set per loaded history, shared by every visible response.
    // Connected sessions negotiate their own cuts with Muse at review time.
    fn saved_fork_reason(&self, message: &str, cx: &mut Context<Self>) -> (Option<&'static str>, bool) {
        let Some(owner) = self.selected.as_ref().filter(|s| {
            self.saved.sidebar.active.as_ref() == Some(*s) && s.task_id.is_some()
        }) else {
            return (Some("Select the saved chat to fork"), false);
        };
        let serial = self.notices.history_serial();
        let mut cache = self.response_actions.fork_points.borrow_mut();
        if let Some((source, loaded, points)) = cache.as_ref() {
            if source == owner && *loaded == serial {
                return (points.reason(message), matches!(points, ForkPoints::ReadFailed));
            }
        }
        let owner = owner.clone();
        *cache = Some((owner.clone(), serial, ForkPoints::Checking));
        let profile = self.saved.profile.clone();
        let read = cx.background_executor().spawn(async move {
            use musebench_platform::ordinary_profile::OrdinarySavedRelations;
            let result = OrdinarySavedRelations::retained_reply_ids(
                profile, &owner.project_id, owner.task_id.as_deref().unwrap_or_default(),
                Instant::now() + READ_BUDGET,
            );
            let points = match result {
                Ok(Some(ids)) => ForkPoints::Retained(ids),
                Ok(None) => ForkPoints::Unavailable,
                Err(_) => ForkPoints::ReadFailed,
            };
            (owner, points)
        });
        cx.spawn(async move |this, cx| {
            let (owner, points) = read.await;
            let _ = this.update(cx, |view, cx| {
                let Some((source, loaded, pending)) = view.response_actions.fork_points.get_mut() else { return };
                if *source == owner && *loaded == serial {
                    *pending = points;
                    cx.notify();
                }
            });
        }).detach();
        (ForkPoints::Checking.reason(message), false)
    }
}
#[::core::prelude::v1::test]
fn saved_fork_points_offer_only_a_retained_assistant_cut() {
    let points = ForkPoints::Retained(["kept".to_string()].into_iter().collect());
    assert_eq!(points.reason("kept"), None);
    assert_eq!(points.reason("older"), Some("Outside saved fork history"));
    for state in [ForkPoints::Checking, ForkPoints::ReadFailed, ForkPoints::Unavailable] {
        assert!(state.reason("kept").is_some());
    }
}

impl CopyReceipt {
    fn matches(&self, owner: Option<&Selection>, generation: &str, message: &str, revision: &str, key: &str) -> bool {
        key == if self.quote { "quote" } else { "copy" }
            && owner == Some(&self.owner)
            && generation == self.generation
            && message == self.message
            && revision == self.revision
    }
}

#[::core::prelude::v1::test]
fn interaction_motion_copy_feedback_belongs_to_one_action_and_saved_message() {
    let receipt = CopyReceipt {
        owner: Selection { project_id: "p".into(), task_id: Some("one".into()) },
        generation: "g".into(),
        message: "m".into(),
        revision: "r".into(),
        quote: true,
        _expiry: Task::ready(()),
    };
    let here = Some(&receipt.owner);
    assert!(receipt.matches(here, "g", "m", "r", "quote"));
    assert!(!receipt.matches(here, "g", "m", "r", "copy"));
    assert!(!receipt.matches(None, "g", "m", "r", "quote"));
    assert!(!receipt.matches(here, "g2", "m", "r", "quote"));
    assert!(!receipt.matches(here, "g", "m2", "r", "quote"));
    assert!(!receipt.matches(here, "g", "m", "r2", "quote"));
}

impl ResponseActions {
    fn confirm_copy(&mut self, quote: bool, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some(request) = self.request.as_ref() else { return; };
        self.copied = Some(CopyReceipt {
            owner: request.owner.clone(),
            generation: request.generation.clone(),
            message: request.message.clone(),
            revision: request.revision.clone(),
            quote,
            _expiry: cx.spawn_in(w, async move |view, cx| {
                cx.background_executor().timer(Duration::from_millis(1250)).await;
                let _ = view.update_in(cx, |v, _, cx| {
                    v.response_actions.copied = None;
                    cx.notify();
                });
            }),
        });
    }

    pub(super) fn pending(&self) -> bool {
        self.request.as_ref().is_some_and(|r| !r.reading)
    }
}
impl OrdinaryStartupView {
    pub(super) fn check_response_owner(&mut self) {
        self.discard_stale_message_reader();
        self.reconcile_reply_comparison();
        if self.response_actions.copied.as_ref().is_some_and(|receipt|
            self.selected.as_ref() != Some(&receipt.owner)
                || self.saved.generation != receipt.generation
        ) {
            self.response_actions.copied = None;
        }
        if self.response_actions.request.as_ref().is_some_and(|r| {
            self.section != Section::Code
                || self.opening || self.closing || self.has_full_view()
                || self.document_viewer.is_some()
                || self.selected.as_ref() != Some(&r.owner)
                || self.saved.sidebar.active.as_ref() != Some(&r.owner)
                || self.saved.generation != r.generation
                || !self
                    .messages
                    .iter()
                    .any(|m| m.id == r.message && m.response_revision() == r.revision)
        }) {
            self.response_actions.request = None;
        }
    }
    pub(super) fn response_action(
        &mut self,
        id: &str,
        rev: &str,
        action: Action,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(owner) = self
            .selected
            .clone()
            .filter(|selected| self.section == Section::Code && !self.closing && !self.opening
                && self.saved.sidebar.active.as_ref() == Some(selected)
                && self.document_viewer.is_none() && !self.has_full_view())
        else {
            return;
        };
        let Some(task) = owner.task_id.clone() else {
            return;
        };
        let Some(msg) = self.messages.iter().find(|m| {
            !m.omitted() && m.id == id
                && (m.role == "assistant"
                    || m.role == "user" && matches!(action, Action::Copy | Action::Quote))
                && m.response_revision() == rev
                && (matches!(action, Action::Like(_)) || !m.incomplete_response())
        }) else {
            return;
        };
        if matches!(action, Action::DraftSkill) && (!cfg!(feature = "standalone") || self.busy()) {
            return;
        }
        if let Action::Like(expected) = action {
            if msg.is_helpful() != Some(expected) {
                return;
            }
        }
        if self.response_actions.request.as_ref().is_some_and(|r| {
            r.reading && matches!(action, Action::Read) && r.owner == owner && r.message == id
        }) {
            self.response_actions.request = None;
            self.status = "Reading stopped.".into();
            cx.notify();
            return;
        }
        if self.response_actions.pending() || self.history_tools.exporting {
            return;
        }
        let schema_text = if matches!(action, Action::ValidateSchema) {
            match cx.read_from_clipboard().and_then(|c| c.text()) {
                Some(text) if text.len() <= schema::MAX_BYTES => Some(text),
                _ => { self.status = "Copy a JSON schema of at most 256 KiB to the clipboard first.".into(); cx.notify(); return; }
            }
        } else { None };
        let user = msg.role == "user";
        let token = Arc::new(AtomicBool::new(false));
        let cancel = token.clone();
        let id = id.to_owned();
        let rev = rev.to_owned();
        let profile = self.saved.profile.clone();
        let project = owner.project_id.clone();
        self.response_actions.request = Some(Request {
            owner: owner.clone(),
            generation: self.saved.generation.clone(),
            message: id.clone(),
            revision: rev.clone(),
            reading: matches!(action, Action::Read),
            cancel: token.clone(),
        });
        let msg_id = id.clone();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(6);
            match action {
                Action::Like(current) => SavedReplyFeedback::set(
                    profile.clone(),
                    &project,
                    &task,
                    &id,
                    &rev,
                    current,
                    deadline,
                )
                .map(|value| {
                    ResultValue::Like(value, SavedAppearance::read(profile).ok().map(Arc::new))
                })
                .map_err(|_| {
                    "Feedback changed or could not be saved. Reopen the message to refresh."
                }),
                _ => {
                    let text = if user {
                        message_copy::prompt(profile.clone(), &task, &id, &rev, &token, deadline)
                    } else {
                        OrdinaryWorker::read_complete_saved_reply(
                            profile.clone(), &project, &task, &id, &rev, deadline,
                        ).ok().flatten()
                    }.filter(|s| !s.is_empty())
                        .ok_or("This message changed or its complete text is unavailable.")?;
                    if let Some(schema_text) = schema_text {
                        Ok(ResultValue::Validation(schema::validate(&schema_text, &text)))
                    } else if matches!(action, Action::DraftSkill) {
                        validate_skill_reply(&text)?;
                        let owner = SavedCustomize::open(profile, &project, Some(&task), deadline)
                            .map_err(|_| "Couldn’t verify this project for skill editing.")?;
                        Ok(ResultValue::Skill(text, Box::new(owner)))
                    } else if matches!(action, Action::Quote) {
                        message_copy::quote(text).map(ResultValue::Text)
                            .ok_or("This message is too large to copy as a quote.")
                    } else {
                        Ok(ResultValue::Text(text))
                    }
                }
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let playback = this
                .update_in(cx, |v, w, cx| {
                    // The settings envelope also contains feedback. Keep the settings editor
                    // bound to that postimage even if the user has since switched chats.
                    if let Ok(ResultValue::Like(_, Some(fresh))) = &result {
                        if !v.appearance.writing
                            && v.appearance
                                .review
                                .as_ref()
                                .is_some_and(|prior| prior.value == fresh.value)
                        {
                            v.appearance.review = Some(fresh.clone());
                        }
                    }
                    v.check_response_owner();
                    if cancel.load(Ordering::Acquire) {
                        return None;
                    }
                    let mut speak = None;
                    match result {
                        Ok(ResultValue::Like(value, _)) => {
                            if let Some(m) = v.messages.iter_mut().find(|m| m.id == msg_id) {
                                m.set_helpful(value);
                            }
                            v.status = if value {
                                "Feedback saved on this device."
                            } else {
                                "Feedback removed."
                            }
                            .into();
                        }
                        Ok(ResultValue::Validation(message)) => { v.status = message; }
                        Ok(ResultValue::Skill(text, owner)) => {
                            v.open_reply_skill(text, *owner, w, cx);
                        }
                        Ok(ResultValue::Text(text)) if matches!(action, Action::Copy | Action::Quote) => {
                            cx.write_to_clipboard(ClipboardItem::new_string(text));
                            v.response_actions.confirm_copy(matches!(action, Action::Quote), w, cx);
                            v.status = if matches!(action, Action::Quote) {
                                "Message copied as a Markdown quote."
                            } else if user {
                                "Complete prompt text copied."
                            } else {
                                "Complete response copied."
                            }.into();
                        }
                        Ok(ResultValue::Text(text)) => {
                            v.status = "Reading the response…".into();
                            speak = Some(text);
                        }
                        Err(e) => v.status = e.into(),
                    }
                    if speak.is_none() {
                        v.response_actions.request = None;
                    }
                    cx.notify();
                    speak
                })
                .ok()
                .flatten();
            let Some(text) = playback else {
                return;
            };
            let (tx, rx) = mpsc::sync_channel(1);
            let worker_cancel = cancel.clone();
            if std::thread::Builder::new()
                .name("musebench-local-reading".into())
                .spawn(move || {
                    let value = reading::read(&text, &worker_cancel);
                    let _ = tx.send(value);
                })
                .is_err()
            {
                let _ = this.update(cx, |v, cx| {
                    if !cancel.load(Ordering::Acquire) {
                        v.response_actions.request = None;
                        v.status = "Windows could not start reading.".into();
                        cx.notify();
                    }
                });
                return;
            }
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                if cancel.load(Ordering::Acquire) {
                    return;
                }
                let result = match rx.try_recv() {
                    Ok(v) => v,
                    Err(mpsc::TryRecvError::Empty) => continue,
                    Err(_) => Err("Windows could not finish reading."),
                };
                let _ = this.update(cx, |v, cx| {
                    if !cancel.load(Ordering::Acquire) {
                        v.response_actions.request = None;
                        v.status = result.err().unwrap_or("Finished reading.").into();
                        cx.notify();
                    }
                });
                break;
            }
        })
        .detach();
        cx.notify();
    }
    pub(super) fn render_response_actions(
        &self,
        message: &Message,
        mut group: Stateful<Div>,
        reader_actions: Option<Div>,
        research_actions: Option<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if message.omitted() || !matches!(message.role.as_str(), "assistant" | "user") {
            return group.children(reader_actions).children(research_actions);
        }
        let user = message.role == "user";
        let current = self.response_actions.request.as_ref().filter(|r| {
            r.owner.task_id.as_deref() == self.selected.as_ref().and_then(|s| s.task_id.as_deref())
                && r.message == message.id
        });
        let reading = current.is_some_and(|r| r.reading);
        let pending = self.response_actions.pending();
        let actions = [
            (
                "copy",
                "Copy message",
                (!message.incomplete_response()).then_some(Action::Copy),
            ),
            (
                "quote",
                "Copy as quote",
                (!message.incomplete_response()).then_some(Action::Quote),
            ),
            (
                "validate-schema",
                "Validate JSON against clipboard schema",
                (!message.incomplete_response()).then_some(Action::ValidateSchema),
            ),
            (
                "read",
                if reading {
                    "Stop reading"
                } else {
                    "Read aloud"
                },
                (!message.incomplete_response()).then_some(Action::Read),
            ),
            #[cfg(feature = "standalone")]
            (
                "draft-skill",
                "Draft skill from reply",
                (!message.incomplete_response() && !self.busy()).then_some(Action::DraftSkill),
            ),
            (
                "helpful",
                if message.is_helpful() == Some(true) {
                    "Remove like"
                } else {
                    "Like response"
                },
                message.is_helpful().map(Action::Like),
            ),
        ];
        let mut row = div()
            .id(SharedString::from(format!(
                "ordinary.saved.reply.{}.actions",
                message.id
            )))
            .role(Role::Group)
            .aria_label(if user { "Prompt actions" } else { "Response actions" })
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(2.));
        if user { row = row.justify_end(); }
        let identity = (self.selected.clone(), message.id.clone(), message.response_revision().to_owned());
        let expanded = self.response_actions.expanded.as_ref() == Some(&identity);
        let target = ReplyTarget {
            message: message.id.clone(),
            revision: message.response_revision().to_owned(),
            turn: message.turn_id.clone(),
        };
        if !user && target.turn.is_some() {
            let review = target.clone();
            row = row.child(
                Button::new(SharedString::from(format!(
                    "ordinary.saved.reply.{}.changes",
                    target.message
                )))
                .ghost().compact().rounded_full().px_3()
                .bg(cx.theme().primary.opacity(0.13))
                .icon(ShellIcon::FileDiff).label("Review changes")
                .tooltip("Review changes from this reply").accessibility_label("Review changes from this reply")
                .on_activate(
                    self.chat_selection_busy() || self.closing,
                    cx.listener(move |v, _, w, cx| v.read_reply_changes(review.clone(), w, cx)),
                ),
            );
        }
        // Keep the primary actions and disclosure in place as the tools open.
        let mut tools = div().flex().flex_wrap().items_center().gap(px(2.))
            .min_w_0().w_full().rounded_xl().px_2().py_1().bg(cx.theme().muted.opacity(0.55));
        for (key, label, action) in actions {
            if user && !matches!(key, "copy" | "quote") { continue; }
            let secondary = !user && matches!(key, "quote" | "validate-schema" | "draft-skill");
            if secondary && !expanded {
                continue;
            }
            if key == "helpful" && action.is_none() { continue; }
            let copied = self.response_actions.copied.as_ref().is_some_and(|receipt| {
                receipt.matches(self.selected.as_ref(), &self.saved.generation,
                    &message.id, message.response_revision(), key)
            });
            let icon = match key {
                _ if copied => ShellIcon::Check,
                "copy" => ShellIcon::Copy,
                "quote" => ShellIcon::Quote,
                "read" => ShellIcon::Volume2,
                "validate-schema" => ShellIcon::FileDiff,
                "draft-skill" => ShellIcon::PencilLine,
                _ => ShellIcon::ThumbsUp,
            };
            let id = message.id.clone();
            let revision = message.response_revision().to_owned();
            let owner = self.selected.clone();
            let generation = self.saved.generation.clone();
            let button = Button::new(SharedString::from(format!("ordinary.saved.reply.{id}.{key}")))
                .ghost().compact().rounded_full().icon(icon)
                .tooltip(if copied { "Copied" } else { label }).accessibility_label(label)
                .when(copied, |button| button.text_color(cx.theme().primary))
                .selected(matches!(action, Some(Action::Like(true))) || key == "read" && reading)
                .on_activate(
                    pending || action.is_none() || self.closing
                        || self.history_tools.exporting && !(key == "read" && reading),
                    cx.listener(move |v, _, w, cx| {
                        if v.selected != owner || v.saved.generation != generation { return; }
                        if let Some(action) = action {
                            v.response_action(&id, &revision, action, w, cx);
                        }
                    }),
                );
            let control = interaction_motion::confirm(button, copied, cx);
            if secondary {
                tools = tools.child(control);
            } else {
                row = row.child(control);
            }
        }
        if user { return group.child(row.children(reader_actions)); }
        if expanded {
            tools = tools.children(reader_actions).children(research_actions)
                .children(self.reply_comparison_button(message,cx).map(|button| button.ghost().compact()));
            let fork = target.clone();
            let connected = self.local_cli.connected_muse();
            let (reason, retry) = if connected {
                (None, false)
            } else {
                self.saved_fork_reason(&fork.message, cx)
            };
            let owner = self.selected.clone();
            let serial = self.notices.history_serial();
            let fork_button = Button::new(SharedString::from(format!(
                    "ordinary.saved.reply.{}.fork",
                    target.message
                )))
                .ghost().compact();
            let fork_button = if let Some(reason) = reason {
                fork_button.icon(if retry {ShellIcon::RefreshCw} else {ShellIcon::GitFork})
                    .tooltip(reason).accessibility_label(reason)
            } else {
                fork_button.icon(ShellIcon::GitFork).tooltip("Fork from here").accessibility_label("Fork from here")
            };
            tools = tools.child(
                fork_button
                .on_activate(
                    if connected {
                        self.background_writes_active() || self.chat_selection_busy()
                    } else {
                        self.busy() || (reason.is_some() && !retry)
                    } || self.closing,
                    cx.listener(move |v, _, w, cx| {
                        if v.selected != owner || v.notices.history_serial() != serial
                            || v.local_cli.connected_muse() != connected || v.closing
                        {
                            return;
                        }
                        if retry {
                            *v.response_actions.fork_points.get_mut() = None;
                            cx.notify();
                            return;
                        }
                        if reason.is_some() { return; }
                        v.response_actions.request = None;
                        if v.local_cli.connected_muse() {
                            v.open_native_fork_from_reply(fork.clone(), w, cx);
                        } else {
                            v.load_related_chats_from_reply(fork.clone(), w, cx);
                        }
                    }),
                ),
            );
        }
        let more = if expanded { "Fewer reply actions" } else { "More reply actions" };
        row = row.child(Button::new(SharedString::from(format!("ordinary.saved.reply.{}.more", message.id)))
            .ghost().compact().rounded_full().icon(ShellIcon::Ellipsis).selected(expanded)
            .tooltip(more).accessibility_label(more)
            .on_activate(self.closing, cx.listener(move |v, _, _, cx| {
                if v.selected == identity.0 && !v.closing {
                    let Some(index) = v.messages.iter().position(|m| {
                        m.id == identity.1 && m.response_revision() == identity.2
                    }) else { return };
                    if let Some((_, id, revision)) = &v.response_actions.expanded {
                        if let Some(previous) = v.messages.iter().position(|m| {
                            &m.id == id && m.response_revision() == revision.as_str()
                        }).filter(|i| *i != index) {
                            v.history_viewport.state.remeasure_items(previous..previous + 1);
                        }
                    }
                    v.response_actions.expanded = (!expanded).then(|| identity.clone());
                    v.history_viewport.state.remeasure_items(index..index + 1);
                    cx.notify();
                }
            })));
        if let Some(time) = message
            .at
            .as_deref()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(s).ok())
        {
            let time = time.with_timezone(&chrono::Local);
            row = row.child(
                div()
                    .id(SharedString::from(format!(
                        "ordinary.saved.reply.{}.time",
                        message.id
                    )))
                    .role(Role::Label)
                    .text_size(px(11.))
                    .text_color(cx.theme().muted_foreground)
                    .px(px(5.))
                    .aria_value(time.format("%Y-%m-%d %H:%M %Z").to_string())
                    .child(time.format("%H:%M").to_string()),
            );
        }
        group = group.child(row);
        if expanded { group = group.child(tools); }
        group
    }
}
enum ResultValue {
    Text(String),
    Validation(String),
    Skill(String, Box<SavedCustomize>),
    Like(bool, Option<Arc<SavedAppearance>>),
}

fn validate_skill_reply(text: &str) -> Result<(), &'static str> {
    if text.trim().is_empty() || text.contains('\0') {
        return Err("This reply cannot be used as skill instructions.");
    }
    if text.encode_utf16().count() > 20_000 {
        return Err("This reply exceeds the skill limit of 20,000 characters. Copy a shorter selection into a new skill.");
    }
    Ok(())
}

#[::core::prelude::v1::test]
fn reply_skill_checks_the_complete_body_without_truncation() {
    let limit = "😀".repeat(10_000);
    assert!(validate_skill_reply(&limit).is_ok());
    assert!(validate_skill_reply(&(limit + "x")).is_err());
    assert!(validate_skill_reply("   \n").is_err());
    assert!(validate_skill_reply("a\0b").is_err());
}
