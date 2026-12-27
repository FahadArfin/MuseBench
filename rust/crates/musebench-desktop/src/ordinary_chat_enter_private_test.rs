//! A real GPUI Enter on an isolated Windows desktop. Only the executable
//! is substituted. No direct submit, confirm or message injection here.
use super::*;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::thread;

const REQUEST: &str = "Review this local note Ω.";
const ANSWER: &str = "Pinned inert answer Ω.";

#[derive(Default)]
struct Capture {
    ready: Option<Instant>,
    pending: Option<thread::JoinHandle<Result<(), String>>>,
}

impl Capture {
    // Hold the next fixture segment until PrintWindow has actually completed.
    // The window thread must remain free to process paint messages.
    fn take(&mut self, w: &Window, name: &'static str) -> Result<bool, String> {
        if self.ready.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(320) {
            return Ok(false);
        }
        if let Some(worker) = &self.pending {
            if !worker.is_finished() {
                return Ok(false);
            }
            self.pending
                .take()
                .unwrap()
                .join()
                .map_err(|_| "Capture worker stopped")??;
            self.ready = None;
            return Ok(true);
        }
        let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(w).unwrap().as_raw()
        else {
            return Err("Expected the native Windows chat".into());
        };
        let hwnd = handle.hwnd.get();
        self.pending = Some(thread::spawn(move || {
            let bytes = crate::capture_windows::capture_client_jpeg(hwnd)?;
            fs::write(name, bytes).map_err(|e| e.to_string())
        }));
        Ok(false)
    }
}

// Keep asynchronous results off the UI thread until the in-flight frame is captured.
thread_local! {
    static TOOLBAR: std::cell::Cell<Vec<gpui::Bounds<gpui::Pixels>>> = const { std::cell::Cell::new(Vec::new()) };
    static EDITOR: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static HOLD: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(in crate::ordinary_startup_view) fn record_toolbar(
    bounds: Vec<gpui::Bounds<gpui::Pixels>>, _: &mut Window, _: &mut App,
) {
    TOOLBAR.set(bounds);
}

pub(in crate::ordinary_startup_view) fn holding_editor() -> bool {
    EDITOR.get()
}

pub(in crate::ordinary_startup_view) fn holding_capture() -> bool {
    HOLD.get()
}

type Target = Option<gpui::Point<gpui::Pixels>>;
thread_local! {
    static ROWS: std::cell::RefCell<std::collections::HashMap<String, gpui::Point<gpui::Pixels>>> =
        std::cell::RefCell::new(std::collections::HashMap::new());
}

pub(in crate::ordinary_startup_view) fn record_row(id: &str, point: gpui::Point<gpui::Pixels>) {
    ROWS.with(|rows| rows.borrow_mut().insert(id.to_owned(), point));
}

fn click_row(id: &str, w: &mut Window, cx: &mut App) -> Result<(), String> {
    click(ROWS.with(|rows| rows.borrow().get(id).copied()), w, cx)
}
thread_local! {
    static CANCEL: std::cell::Cell<Target> = const { std::cell::Cell::new(None) };
    static SETUP: std::cell::Cell<Target> = const { std::cell::Cell::new(None) };
    static IMPORT: std::cell::Cell<Target> = const { std::cell::Cell::new(None) };
    static BACK: std::cell::Cell<Target> = const { std::cell::Cell::new(None) };
    static STOP: std::cell::Cell<Target> = const { std::cell::Cell::new(None) };
    static RESET: std::cell::Cell<Target> = const { std::cell::Cell::new(None) };
    static FAIL_NEXT_READ: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub(in crate::ordinary_startup_view) fn fail_history_read() -> bool {
    FAIL_NEXT_READ.replace(false)
}

pub(in crate::ordinary_startup_view) fn remember_setup(
    boxes: Vec<gpui::Bounds<gpui::Pixels>>, _: &mut Window, _: &mut App,
) {
    SETUP.set(boxes.last().map(|b| b.center()));
}
pub(in crate::ordinary_startup_view) fn remember_import(
    boxes: Vec<gpui::Bounds<gpui::Pixels>>, _: &mut Window, _: &mut App,
) {
    IMPORT.set(boxes.get(2).map(|b| b.center()));
}
pub(in crate::ordinary_startup_view) fn remember_back(
    boxes: Vec<gpui::Bounds<gpui::Pixels>>, _: &mut Window, _: &mut App,
) {
    BACK.set(boxes.last().map(|b| b.center()));
}

pub(in crate::ordinary_startup_view) fn remember_cancel(
    boxes: Vec<gpui::Bounds<gpui::Pixels>>,
    _: &mut Window,
    _: &mut App,
) {
    CANCEL.set(boxes.first().map(|b| b.center()));
}

pub(in crate::ordinary_startup_view) fn remember_stop(
    boxes: Vec<gpui::Bounds<gpui::Pixels>>,
    _: &mut Window,
    _: &mut App,
) {
    STOP.set(boxes.last().map(|b| b.center()));
}

pub(in crate::ordinary_startup_view) fn remember_reset(
    boxes: Vec<gpui::Bounds<gpui::Pixels>>,
    _: &mut Window,
    _: &mut App,
) {
    RESET.set(boxes.get(1).map(|b| b.center()));
}

pub(in crate::ordinary_startup_view) fn click(position: Target, w: &mut Window, cx: &mut App) -> Result<(), String> {
    use ::gpui::{InputEvent as _, MouseButton, MouseDownEvent, MouseUpEvent};
    let position = position.ok_or("No visible control")?;
    w.defer(cx, move |w, cx| {
        w.dispatch_event(
            MouseDownEvent {
                position,
                modifiers: Default::default(),
                button: MouseButton::Left,
                click_count: 1,
                first_mouse: false,
            }
            .to_platform_input(),
            cx,
        );
        w.dispatch_event(
            MouseUpEvent {
                position,
                modifiers: Default::default(),
                button: MouseButton::Left,
                click_count: 1,
            }
            .to_platform_input(),
            cx,
        );
    });
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Saved,
    Project,
    Welcome,
    Quick,
    Mixed,
    Background,
    FinishAway,
    Reload,
    Keyboard,
    Cancel,
    Escape,
    Auth,
    SignedOut,
    Overlap,
    Legacy,
    Disconnected,
}

impl Mode {
    fn hub(self) -> bool {
        matches!(self, Self::Project | Self::Mixed)
    }
    fn welcome(self) -> bool {
        matches!(self, Self::Welcome | Self::Quick)
    }
    fn connected(self) -> bool {
        matches!(self, Self::Saved | Self::Keyboard | Self::Cancel)
    }
}

#[derive(Debug, Clone, Copy)]
enum Step {
    Ready,
    Draft,
    HubRow,
    Switch,
    Returning,
    Preference,
    CaptureSave(&'static str),
    Approval(&'static str),
    Dictate,
    Access(bool),
    Enter,
    Delta(usize),
    FixModel,
    Retry,
    Auth,
    Account,
    VoiceOptions,
    KeySaved,
    ResumeDraft,
    Stopped,
    Background,
    Resumed,
    Reload,
    Final,
    Away,
    Returned,
    Close,
}

struct Journey {
    toolbar: Vec<gpui::Bounds<gpui::Pixels>>,
    preference_editor: Option<gpui::FocusHandle>,
    step: Step,
    deadline: Instant,
    mode: Mode,
    retrying: bool,
    project: String,
    task: Option<String>,
    other: Selection,
    folder: PathBuf,
    image: Arc<VerifiedMuseExecutable>,
    selection: String,
    shot: Capture,
}

impl Journey {
    fn advance(
        &mut self,
        view: &mut OrdinaryStartupView,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<bool, String> {
        if Instant::now() > self.deadline || view.local_cli.uncertain {
            return Err(format!(
                "Chat Enter stopped at {:?}: {} / {} (hub={} busy={} creating={} draft={} newline={} enter={:?})",
                self.step, view.status, view.local_cli.notice, view.section == Section::Overview,
                view.busy(), view.navigation.creating_chat,
                view.hub_request_matches(&self.project, REQUEST, cx),
                view.overview.fixture_hub_input().is_some_and(|i| i.read(cx).value().contains('\n')),
                view.appearance.review.as_ref().map(|r| r.value.enter_to_send)
            ));
        }
        let cli = &view.local_cli;
        let marker = self.folder.join("chat-enter.dispatches");
        if marker.exists() && fs::metadata(&marker).unwrap().len() > 1 {
            return Err("One Enter started more than one CLI request".into());
        }
        match self.step {
            Step::Ready if !view.busy() && w.is_visible() => {
                if self.mode.welcome() {
                    view.welcome_open = true;
                    if self.mode == Mode::Quick {
                        view.choose_welcome_project(None, w, cx);
                    }
                    view.navigation
                        .request
                        .read(cx)
                        .focus_handle(cx)
                        .focus(w, cx);
                } else if self.mode.hub() {
                    if !view.open_project_overview(self.project.clone(), w, cx) {
                        return Err("Could not open the empty project".into());
                    }
                } else if self.mode.connected() {
                    let owner = view.cli_target().ok_or("No saved chat")?;
                    view.local_cli.attempt = view.next_connection_attempt().ok_or("No CLI slot")?;
                    view.local_cli.owner = Some(owner.clone());
                    view.local_cli.selection = self.selection.clone();
                    view.connect_restricted_image(
                        owner,
                        self.image.clone(),
                        MuseImagePicker::private_window_lifetime(&self.selection, w),
                        cx,
                    );
                }
                self.step = if self.mode == Mode::Disconnected {
                    use musebench_platform::ordinary_profile::{SidebarCollection, SidebarSection};
                    let group = SidebarSection::Chats(self.project.clone());
                    let page = SidebarCollection::open(view.saved.profile.clone(), group,
                        Instant::now() + Duration::from_secs(5)).map_err(|_| "Missing chats")?;
                    view.projects_collapsed = false;
                    view.saved.sidebar.collections.restore(page);
                    view.navigate_saved(navigation::Action::Project(self.project.clone()), w, cx);
                    Step::HubRow
                } else { Step::Draft };
            }
            Step::HubRow if !view.busy() && view.overview.ready() => {
                use musebench_platform::ordinary_profile::SidebarSection;
                let group = SidebarSection::Chats(self.project.clone());
                let row = view.section_rows(&group).iter().find(|r| Some(&r.id) == self.task.as_ref())
                    .ok_or("Project lost its chat")?.clone();
                view.navigate_saved(navigation::Action::Listed(row), w, cx);
                self.step = Step::Switch;
            }
            Step::Switch if !view.busy() && view.composer.preview_ready(&view.selected) => {
                if !self.shot.take(w, "chat-before-switch.jpg")? { return Ok(false); }
                self.toolbar = TOOLBAR.take();
                if self.toolbar.len() < 6 { return Err("Incomplete chat toolbar".into()); }
                HOLD.set(true);
                click_row(self.other.task_id.as_deref().unwrap(), w, cx)?;
                self.step = Step::Returning;
            }
            Step::Returning if HOLD.get() => {
                if !view.navigation.switching_chat || !view.steady_chat() { return Err("Lost switch".into()); }
                if !self.shot.take(w, "chat-switch.jpg")? { return Ok(false); }
                if self.toolbar != TOOLBAR.take() { return Err("Toolbar moved during navigation".into()); }
                for _ in 0..12 {
                    click_row(self.task.as_deref().unwrap(), w, cx)?;
                    click_row(self.other.task_id.as_deref().unwrap(), w, cx)?;
                }
                EDITOR.set(true);
                HOLD.set(false);
            }
            Step::Returning if EDITOR.get() && !view.workspace_read_pending() && view.opening_chat_editor() => {
                if !self.shot.take(w, "chat-opening.jpg")? { return Ok(false); }
                let opening = TOOLBAR.take();
                if self.toolbar != opening {
                    return Err(format!("Toolbar changed while opening: {:?} -> {:?}", self.toolbar, opening));
                }
                if view.selected.as_ref() != Some(&self.other) { return Err("Wrong first chat".into()); }
                for _ in 0..12 {
                    click_row(self.other.task_id.as_deref().unwrap(), w, cx)?;
                    click_row(self.task.as_deref().unwrap(), w, cx)?;
                }
                EDITOR.set(false);
            }
            Step::Returning if !view.busy() && view.composer.preview_ready(&view.selected) => {
                if view.navigation.sidebar_switch.is_some() { return Ok(false); }
                if view.selected.as_ref().and_then(|s| s.task_id.as_ref()) != self.task.as_ref() {
                    return Err("Rapid clicks lost the final selection".into());
                }
                for _ in 0..8 { click_row(self.task.as_deref().unwrap(), w, cx)?; }
                self.step = Step::Preference;
            }
            Step::Preference if view.section == Section::Code && !view.busy()
                && view.composer.preview_ready(&view.selected) => {
                use musebench_platform::ordinary_profile::SavedOptionChange;
                self.preference_editor = view.composer.focus_input(cx);
                if self.preference_editor.is_none() || !self.shot.take(w, "chat-before-control.jpg")? { return Ok(false); }
                HOLD.set(true);
                view.save_chat_control(SavedOptionChange::Reasoning("medium".into()), cx);
                if !view.changing_chat_controls() || view.workspace_read_pending() { return Err("Lost preference layout".into()); }
                self.step = Step::CaptureSave("ask");
            }
            Step::CaptureSave(expected) => {
                if !view.steady_chat() || view.workspace_read_pending() { return Err("Lost pending save".into()); }
                let name = if expected == "ask" { "chat-reasoning.jpg" } else { "chat-approval.jpg" };
                if !self.shot.take(w, name)? { return Ok(false); }
                HOLD.set(false);
                self.step = Step::Approval(expected);
            }
            Step::Approval(expected) if !view.busy() && view.composer.preview_ready(&view.selected) => {
                use musebench_platform::ordinary_profile::SavedOptionChange;
                let (approval, effort) = view.composer.saved_chat_controls().ok_or("Missing controls")?;
                if approval != expected || effort != "medium" || view.workspace_read_pending()
                    || self.preference_editor != view.composer.focus_input(cx) {
                    return Err("Preference save changed chat or lost settings".into());
                }
                // Exercise actual saves only in this disposable profile. Restore Ask before Enter.
                let next = if expected == "ask" { "auto" } else { "ask" };
                HOLD.set(next == "auto");
                view.save_chat_control(SavedOptionChange::Approval(next.into()), cx);
                if !view.changing_chat_controls() || view.workspace_read_pending() {
                    return Err("Approval triggered workspace read".into());
                }
                self.step = if next == "ask" { Step::Dictate } else { Step::CaptureSave(next) };
            }
            Step::Dictate if !view.busy() && view.composer.preview_ready(&view.selected) => {
                if self.preference_editor != view.composer.focus_input(cx) || view.workspace_read_pending()
                    || !matches!(view.composer.saved_chat_controls(), Some((a, e)) if a == "ask" && e == "medium") {
                    return Err("Changed editors or lost settings after restoring approval".into());
                }
                view.fixture_voice_setup(1, w, cx);
                if !self.shot.take(w, "chat-dictate.jpg")? { return Ok(false); }
                view.dismiss_live_voice(w, cx);
                self.step = Step::Access(false);
            }
            Step::Access(full) if !view.busy() => {
                if cli.review.is_none() {
                    view.review_composer_access(full, w, cx);
                    return Ok(false);
                }
                let check = if full { Check::Connect } else { Check::RestrictedAccess };
                if cli.expanded || !view.composer_access_current() || !view.changing_chat_controls()
                    || self.preference_editor != view.composer.focus_input(cx) || view.workspace_read_pending()
                    || cli.review.as_ref().map(|(_, c)| *c) != Some(check) || marker.exists() {
                    return Err("Unexpected access review".into());
                }
                let image = if full { "chat-full.jpg" } else { "chat-restricted.jpg" };
                if !self.shot.take(w, image)? { return Ok(false); }
                click(CANCEL.take(), w, cx)?;
                self.step = if full { Step::Draft } else { Step::Access(true) };
            }
            Step::Draft if !view.busy() => {
                if self.mode == Mode::Disconnected && (cli.review.is_some() || cli.composer_access.is_some()) {
                    return Err("Cancel left access review open".into());
                }
                if self.mode.hub() || self.mode.welcome() {
                    let input = if self.mode.welcome() {
                        view.navigation.request.clone()
                    } else {
                        if !view.overview.ready() {
                            return Ok(false);
                        }
                        view.overview
                            .fixture_hub_input()
                            .ok_or("Missing project input")?
                    };
                    input.update(cx, |f, cx| {
                        f.set_value(REQUEST, w, cx);
                        f.set_selected_range(REQUEST.len()..REQUEST.len(), cx);
                        f.focus(w, cx);
                    });
                    view.arm_fixture_chat_discovery(self.image.clone(), self.selection.clone());
                } else {
                    if (self.mode.connected() && !view.composer_restricted())
                        || !view.insert_recalled_prompt(REQUEST.into(), w, cx)
                    {
                        return Ok(false);
                    }
                    if !self.mode.connected()
                        && !matches!(self.mode, Mode::SignedOut | Mode::Overlap)
                    {
                        view.arm_fixture_chat_discovery(self.image.clone(), self.selection.clone());
                    }
                }
                self.step = Step::Enter;
            }
            Step::Enter if !view.busy() => {
                let focused = if self.mode.welcome() {
                    view.navigation
                        .request
                        .read(cx)
                        .focus_handle(cx)
                        .is_focused(w)
                } else if self.mode.hub() {
                    view.hub_request_matches(&self.project, REQUEST, cx)
                        && view
                            .overview
                            .fixture_hub_input()
                            .is_some_and(|f| f.read(cx).focus_handle(cx).is_focused(w))
                } else {
                    view.composer
                        .focus_input(cx)
                        .is_some_and(|f| f.is_focused(w))
                };
                let image = if self.retrying {
                    "chat-retry.jpg"
                } else {
                    "chat-draft.jpg"
                };
                if !focused || !self.shot.take(w, image)? {
                    return Ok(false);
                }
                if marker.exists() {
                    return Err("Dispatched before Enter".into());
                }
                w.defer(cx, |w, cx| {
                    w.dispatch_keystroke(Keystroke::parse("enter").unwrap(), cx);
                });
                self.step = match self.mode {
                    Mode::Auth | Mode::SignedOut | Mode::Overlap => Step::Auth,
                    Mode::Legacy if !self.retrying => {
                        self.retrying = true;
                        Step::FixModel
                    }
                    _ => Step::Delta(0),
                };
            }
            Step::FixModel
                if !view.busy()
                    && RESET.get().is_some()
                    && view.composer.fixture_draft_matches(REQUEST, cx) =>
            {
                if marker.exists() || !cli.notice.contains("model or reasoning") {
                    return Err("The unavailable model was sent or not explained".into());
                }
                if !self.shot.take(w, "chat-model.jpg")? {
                    return Ok(false);
                }
                click(RESET.get(), w, cx)?;
                self.step = Step::Retry;
            }
            Step::Retry
                if !view.busy()
                    && view.composer.fixture_draft_matches(REQUEST, cx)
                    && cli.notice.is_empty()
                    && !cli.turn.inline() =>
            {
                if marker.exists() {
                    return Err("Model change submitted a draft automatically".into());
                }
                view.arm_fixture_chat_discovery(self.image.clone(), self.selection.clone());
                view.composer
                    .focus_input(cx)
                    .ok_or("Missing editor")?
                    .focus(w, cx);
                self.step = Step::Enter;
            }
            Step::Auth
                if !view.busy()
                    && !cli.turn.active()
                    && (if self.mode == Mode::Overlap {
                        cli.notice
                            == musebench_platform::process::OrdinaryWorker::CHAT_PROFILE_OVERLAP
                    } else {
                        cli.notice.contains("Sign in to Muse")
                    })
                    && view.composer.fixture_draft_matches(REQUEST, cx) =>
            {
                if matches!(self.mode, Mode::SignedOut | Mode::Overlap)
                    && (marker.exists()
                        || view.messages.iter().any(|m| m.role == "user")
                        || view.fixture_live_reply().is_some())
                {
                    return Err("Signed-out draft appeared to be sent".into());
                }
                if !self.shot.take(w, "chat-auth.jpg")? {
                    return Ok(false);
                }
                write_new(
                    Path::new("observed.json"),
                    &json!({
                        "task":self.task, "project":self.project, "other": self.other.task_id,
                        "hub":false, "state":"auth",
                    }),
                );
                if self.mode == Mode::SignedOut {
                    click(RESET.get(), w, cx)?;
                    self.step = Step::Account;
                } else {
                    self.step = Step::Close;
                }
            }
            Step::Account if view.fixture_sign_in_ready() && !view.busy() => {
                if !self.shot.take(w, "chat-account.jpg")? {
                    return Ok(false);
                }
                if view.saved.profile.voice_keywords().is_ok() { return Err("Expected a fresh profile".into()); }
                click(SETUP.take(), w, cx)?;
                self.step = Step::VoiceOptions;
            }
            Step::VoiceOptions if IMPORT.get().is_some() => {
                if !self.shot.take(w,"chat-options.jpg")? { return Ok(false); }
                click(IMPORT.take(), w, cx)?;
                self.step = Step::KeySaved;
            }
            Step::KeySaved if view.saved.profile.voice_keywords().is_ok() => {
                if !self.shot.take(w,"chat-key.jpg")? { return Ok(false); }
                view.saved.profile.remove_voice_key().map_err(|_| "Disposable credential cleanup failed")?;
                if view.saved.profile.voice_budget_status().map_err(|_|"No budget")?.cap_dollars != 0 {
                    return Err("Import changed the spending cap".into());
                }
                click(BACK.take(),w,cx)?;
                self.step = Step::ResumeDraft;
            }
            Step::ResumeDraft if view.section==Section::Code && !view.busy()
                && view.composer.fixture_draft_matches(REQUEST,cx) => {
                if marker.exists() { return Err("Back to chat sent the draft".into()); }
                if !self.shot.take(w, "chat-resumed.jpg")? {return Ok(false);}
                self.step = Step::Close;
            }
            Step::Stopped
                if !view.busy()
                    && !cli.turn.active()
                    && view.fixture_live_reply().is_none()
                    && view.composer.fixture_draft_matches("", cx) =>
            {
                if !self.shot.take(w, "chat-stopped.jpg")? {
                    return Ok(false);
                }
                write_new(
                    Path::new("observed.json"),
                    &json!({
                        "task":self.task, "project":self.project, "other": self.other.task_id,
                        "hub":false, "state":"stopped",
                    }),
                );
                self.step = Step::Close;
            }
            Step::Background
                if !view.chat_selection_busy() && view.selected.as_ref() == Some(&self.other) =>
            {
                if view.fixture_live_reply().is_some()
                    || view
                        .messages
                        .iter()
                        .any(|m| m.text == REQUEST || m.text.contains("Pinned inert"))
                    || !view.background_writes_active()
                {
                    return Err("Parked response leaked or was lost".into());
                }
                if !self.shot.take(w, "chat-away.jpg")? {
                    return Ok(false);
                }
                if self.mode == Mode::FinishAway {
                    fs::File::create_new(self.folder.join("chat-enter.ack-1")).unwrap();
                    self.step = Step::Away;
                    return Ok(false);
                }
                view.navigate_saved(
                    navigation::Action::Task(self.project.clone(), self.task.clone().unwrap()),
                    w,
                    cx,
                );
                self.step = Step::Resumed;
            }
            Step::Resumed
                if !view.chat_selection_busy()
                    && view.fixture_live_reply() == Some("Pinned inert") =>
            {
                let temporary = view
                    .local_cli
                    .live_reply(&view.selected, &view.messages)
                    .is_some_and(|row| row.prompt == Some(REQUEST));
                let saved = view
                    .messages
                    .iter()
                    .filter(|m| m.role == "user" && m.text == REQUEST)
                    .count();
                if saved + usize::from(temporary) != 1 {
                    return Err("Resuming a live chat must show its prompt exactly once".into());
                }
                if !self.shot.take(w, "chat-resumed.jpg")? {
                    return Ok(false);
                }
                fs::File::create_new(self.folder.join("chat-enter.ack-0")).unwrap();
                self.step = Step::Delta(1);
            }
            Step::Delta(i) => {
                let Some(text) = view.fixture_live_reply() else {
                    return Ok(false);
                };
                // GPUI polls the process on its own cadence. The first segment
                // may still be displayed just after its acknowledgement.
                if i == 1 && text == "Pinned inert" {
                    return Ok(false);
                }
                let expected = ["Pinned inert", ANSWER][i];
                if text != expected && expected.starts_with(text) {
                    return Ok(false);
                }
                let owner = view.cli_target().ok_or("No selected chat during reply")?;
                if self.mode == Mode::Quick && self.task.is_none() {
                    if owner.project_id == self.project || owner.project_id == self.other.project_id
                    {
                        return Err("No-project chat was put in another project".into());
                    }
                    self.project = owner.project_id.clone();
                }
                if owner.project_id != self.project
                    || cli.owner.as_ref() != Some(&owner)
                    || self.task.is_some() && owner.task_id != self.task
                    || text != expected
                    || fs::read(&marker).ok().as_deref() != Some(&b"1"[..])
                    || view
                        .messages
                        .iter()
                        .any(|m| m.role == "assistant" && m.text == ANSWER)
                {
                    return Err(format!(
                        "Wrong owner, duplicate or invalid live segment {i}"
                    ));
                }
                self.task = owner.task_id;
                if !self
                    .shot
                    .take(w, ["chat-partial.jpg", "chat-live.jpg"][i])?
                {
                    return Ok(false);
                }
                match (self.mode, i) {
                    (Mode::Cancel, 0) => {
                        click(STOP.get(), w, cx)?;
                        self.step = Step::Stopped;
                    }
                    (Mode::Escape, 0) => {
                        // The private desktop is intentionally never the foreground
                        // desktop. Exercise the native shortcut router after its OS gate.
                        if !view.workspace_shortcut(&Keystroke::parse("escape").unwrap(), w, cx) {
                            return Err("Escape did not stop the inline request".into());
                        }
                        self.step = Step::Stopped;
                    }
                    (Mode::Keyboard, 0) => {
                        if view.chat_selection_busy() {
                            return Ok(false);
                        }
                        if !view.workspace_shortcut(&Keystroke::parse("ctrl-tab").unwrap(), w, cx) {
                            return Err("Ctrl+Tab did not switch while streaming".into());
                        }
                        self.step = Step::Background;
                    }
                    (Mode::Reload, 1) => {
                        FAIL_NEXT_READ.set(true);
                        fs::File::create_new(self.folder.join("chat-enter.ack-1")).unwrap();
                        self.step = Step::Reload;
                    }
                    (Mode::Background, 0) | (Mode::FinishAway, 1) => {
                        if view.chat_selection_busy() {
                            return Ok(false);
                        }
                        view.navigate_saved(
                            navigation::Action::Task(
                                self.other.project_id.clone(),
                                self.other.task_id.clone().unwrap(),
                            ),
                            w,
                            cx,
                        );
                        self.step = Step::Background;
                    }
                    _ => {
                        fs::File::create_new(self.folder.join(format!("chat-enter.ack-{i}")))
                            .unwrap();
                        self.step = if i == 0 { Step::Delta(1) } else { Step::Final };
                    }
                }
            }
            Step::Reload if !view.busy() && RESET.get().is_some() => {
                if view.fixture_live_reply() != Some(ANSWER) || cli.turn.active() {
                    return Err("A failed history read lost the completed reply".into());
                }
                if !self.shot.take(w, "chat-reload.jpg")? {
                    return Ok(false);
                }
                click(RESET.get(), w, cx)?;
                self.step = Step::Final;
            }
            Step::Final | Step::Returned
                if !view.busy()
                    && view.composer.fixture_draft_matches("", cx)
                    && view.cli_target().is_some_and(|s| {
                        s.project_id == self.project && s.task_id == self.task
                    }) =>
            {
                let replies = view
                    .messages
                    .iter()
                    .filter(|m| m.role == "assistant")
                    .collect::<Vec<_>>();
                if replies.is_empty() {
                    return Ok(false);
                }
                let prompts = view
                    .messages
                    .iter()
                    .filter(|m| m.role == "user")
                    .collect::<Vec<_>>();
                if replies.len() != 1
                    || replies[0].text != ANSWER
                    || prompts.len() != 1
                    || prompts[0].text != REQUEST
                    || replies[0].turn_id.as_ref() != Some(&prompts[0].id)
                    || view.fixture_live_reply().is_some()
                    || cli.turn.active()
                {
                    return Err(
                        "Expected one saved prompt and reply, with no remaining preview".into(),
                    );
                }
                if matches!(self.step, Step::Final) {
                    if !self.shot.take(w, "chat-final.jpg")? {
                        return Ok(false);
                    }
                    view.navigate_saved(
                        navigation::Action::Task(
                            self.other.project_id.clone(),
                            self.other.task_id.clone().unwrap(),
                        ),
                        w,
                        cx,
                    );
                    self.step = Step::Away;
                } else {
                    if !self.shot.take(w, "chat-returned.jpg")? {
                        return Ok(false);
                    }
                    write_new(
                        Path::new("observed.json"),
                        &json!({
                            "project": self.project, "task": self.task, "prompt": prompts[0].id,
                            "other": self.other.task_id, "hub": self.mode.hub(),
                        }),
                    );
                    self.step = Step::Close;
                }
            }
            Step::Away
                if !view.busy()
                    && !view.background_writes_active()
                    && view.selected.as_ref() == Some(&self.other)
                    && view.composer.fixture_draft_matches("", cx) =>
            {
                if view.fixture_live_reply().is_some()
                    || view
                        .messages
                        .iter()
                        .any(|m| m.text == REQUEST || m.text == ANSWER)
                {
                    return Err("Reply leaked into a different chat".into());
                }
                if self.mode == Mode::FinishAway && !self.shot.take(w, "chat-final.jpg")? {
                    return Ok(false);
                }
                view.navigate_saved(
                    navigation::Action::Task(self.project.clone(), self.task.clone().unwrap()),
                    w,
                    cx,
                );
                self.step = Step::Returned;
            }
            Step::Close => return Ok(view.allow_native_close(w, cx)),
            _ => return Ok(false),
        }
        self.deadline = Instant::now() + Duration::from_secs(45);
        cx.notify();
        Ok(false)
    }
}

pub(in crate::ordinary_startup_view) fn run() {
    use musebench_platform::ordinary_profile::SavedOptionChange;
    let mode = match std::env::var("MB_TEST_FEATURES").as_deref() {
        Ok("enter-saved" | "enter-history-benchmark") => Mode::Saved,
        Ok("enter-project") => Mode::Project,
        Ok("enter-mixed") => Mode::Mixed,
        Ok("enter-welcome") => Mode::Welcome,
        Ok("enter-quick") => Mode::Quick,
        Ok("enter-disconnected") => Mode::Disconnected,
        Ok("enter-background") => Mode::Background,
        Ok("enter-finish-away") => Mode::FinishAway,
        Ok("enter-reload") => Mode::Reload,
        Ok("enter-cancel") => Mode::Cancel,
        Ok("enter-escape") => Mode::Escape,
        Ok("enter-keyboard") => Mode::Keyboard,
        Ok("enter-auth") => Mode::Auth,
        Ok("enter-signed-out") => Mode::SignedOut,
        Ok("enter-overlap") => Mode::Overlap,
        Ok("enter-legacy") => Mode::Legacy,
        _ => panic!("Use verify-native-chat.py"),
    };
    VerifiedMuseExecutable::with_private_window_saved_turn(|image, selection, folder| {
        let run = std::env::current_dir().unwrap();
        let path = run.parent().unwrap().join("disposable-profile");
        if mode == Mode::SignedOut {
            use std::io::Write as _;
            std::fs::File::create_new(run.join("fixture-voice.txt")).unwrap()
                .write_all(b"LLM_inert_test_value").unwrap();
        }
        let intent = crate::ordinary_launch_intent(&[
            "--ordinary-code".into(),
            "--new-native-data-dir".into(),
            path.to_string_lossy().into_owned(),
        ])
        .unwrap();
        let profile =
            Arc::new(OrdinaryProfile::create(intent.profile_request(), intent.scope()).unwrap());
        let prepare = |mode| {
            WorkspaceStart::prepare(
                mode,
                profile.clone(),
                crate::ordinary_payload::OrdinaryPayload::WindowFixture,
                intent.owner_generation().into(),
            )
            .unwrap()
        };
        drop(prepare(OrdinaryProfileMode::New));
        let until = || Instant::now() + Duration::from_secs(12);
        let other = OrdinarySavedNavigation::create_project(
            profile.clone(),
            None,
            None,
            "Archive",
            "",
            "",
            until(),
        )
        .unwrap();
        let task = OrdinarySavedNavigation::create_disconnected_muse(
            profile.clone(),
            &other,
            None,
            "Project outline",
            until(),
        )
        .unwrap();
        let other = Selection {
            project_id: other,
            task_id: Some(task),
        };
        let project = if mode == Mode::Mixed {
            crate::ordinary_startup_view::workspace_visuals::diff_proof::seed_after(
                &profile,
                &path,
                Some(&other),
            )
        } else {
            OrdinarySavedNavigation::create_project(
                profile.clone(),
                Some(&other.project_id),
                other.task_id.as_deref(),
                "Release notes",
                "",
                "",
                until(),
            )
            .unwrap()
        };
        let other = if matches!(mode, Mode::Keyboard | Mode::Disconnected) {
            let id = OrdinarySavedNavigation::create_disconnected_muse(
                profile.clone(),
                &project,
                None,
                "Project notes",
                until(),
            )
            .unwrap();
            Selection {
                project_id: project.clone(),
                task_id: Some(id),
            }
        } else {
            other
        };
        let task = (!mode.hub() && !mode.welcome()).then(|| {
            OrdinarySavedNavigation::create_disconnected_muse(
                profile.clone(),
                &project,
                if matches!(mode, Mode::Keyboard | Mode::Disconnected) {
                    other.task_id.as_deref()
                } else {
                    None
                },
                "Review the note",
                until(),
            )
            .unwrap()
        });
        if mode == Mode::Legacy {
            let options = OrdinarySavedNavigation::review_run_options(
                profile.clone(),
                &project,
                task.as_deref().unwrap(),
                until(),
            )
            .unwrap();
            OrdinarySavedNavigation::change_run_option(
                profile.clone(),
                options,
                SavedOptionChange::Model {
                    id: "missing-model".into(),
                    reasoning: "high".into(),
                },
                until(),
            )
            .unwrap();
        }
        if mode == Mode::Auth {
            fs::File::create_new(folder.join("chat-enter.auth")).unwrap();
        }
        let WorkspaceStart::Saved(saved) = prepare(OrdinaryProfileMode::Existing);
        if std::env::var("MB_TEST_FEATURES").as_deref() == Ok("enter-history-benchmark") {
            saved_history::benchmark::run(saved, run);
            assert!(!folder.join("chat-enter.dispatches").exists());
            return;
        }
        fs::File::create_new(folder.join("chat-enter.paced")).unwrap();
        let mut journey = Journey {
            toolbar: Vec::new(),
            preference_editor: None,
            step: Step::Ready,
            deadline: Instant::now()
                + Duration::from_secs(if mode == Mode::SignedOut { 90 } else { 60 }),
            mode,
            retrying: false,
            project,
            task,
            other,
            folder: folder.into(),
            image,
            selection: selection.into(),
            shot: Capture::default(),
        };
        run_window(
            saved,
            run,
            |_, _, _| {},
            move |view, w, cx| journey.advance(view, w, cx),
        );
        let dispatches = folder.join("chat-enter.dispatches");
        if matches!(mode, Mode::SignedOut | Mode::Overlap) {
            assert!(!dispatches.exists());
        } else {
            assert_eq!(fs::read(dispatches).unwrap(), b"1");
        }
    });
}
