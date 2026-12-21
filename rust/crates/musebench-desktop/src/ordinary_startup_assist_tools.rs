//! Desktop Assist begins read-only. Every additional class of action needs
//! a local choice and each individual request needs exact target approval.
use super::*;
use super::image_tools::visible;
use musebench_platform::{
    ordinary_profile::SavedDesktopAssist,
    process::{DesktopReadAction as Action, DesktopReadRequest as Request},
};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "ordinary_assist_catalog.rs"] mod catalog;
#[path = "ordinary_assist_capture.rs"] mod capture;
#[path = "ordinary_assist_inspect.rs"] mod inspect;
#[path = "ordinary_assist_stop.rs"] mod stop;
#[path = "ordinary_assist_pointer.rs"] mod pointer;

type Read<T> = Result<T, &'static str>;
const EXPIRED: &str = "The selected app or window changed. Request a fresh list.";
const STOPPED: &str = "The Desktop Assist review expired or was stopped.";
const LIMIT: &str = "This preview exceeds the sharing limit.";
const HOLD: Duration = Duration::from_secs(120);

struct WindowRef {
    id: String,
    app: catalog::AppIdentity,
    target: catalog::WindowIdentity,
}

struct Observation {
    id: String,
    window: String,
    buttons: Vec<inspect::ButtonTarget>,
    frame: Option<FrameProof>,
    expires: Instant,
}

#[derive(Default)]
struct Directory {
    apps: Vec<catalog::AppIdentity>,
    windows: Vec<WindowRef>,
    observation: Option<Observation>,
    expires: Option<Instant>,
    turn: String,
}
impl Directory {
    fn app(&self, id: &str) -> Read<&catalog::AppIdentity> {
        self.apps.iter().find(|a| a.id == id).ok_or(EXPIRED)
    }
    fn window(&self, id: &str) -> Read<&WindowRef> {
        self.windows.iter().find(|w| w.id == id).ok_or(EXPIRED)
    }
    fn button(&self, window: &str, observation: &str, reference: &str) -> Read<&inspect::ButtonTarget> {
        self.observation.as_ref()
            .filter(|o| o.id == observation && o.window == window && Instant::now() < o.expires)
            .and_then(|o| o.buttons.iter().find(|b| b.reference == reference)).ok_or(EXPIRED)
    }
    fn usable(&self, turn: &str) -> bool {
        self.turn == turn && self.expires.is_some_and(|time| Instant::now() < time)
    }
    fn description(&self, request: &Request) -> Read<String> {
        if matches!(request.action(), Action::Apps) {
            return Ok("Muse requests the names and identifiers of eligible apps. No window titles are included.".into());
        }
        if !self.usable(request.turn_id()) { return Err(EXPIRED); }
        match request.action() {
            Action::Launch {app} => {
                let app = self.app(app)?;
                if !app.launchable() { return Err(EXPIRED); }
                Ok(format!("Start {} without arguments? The program may reopen saved work or connect to its services.\n{}\nApp ID · {}",
                    visible(&app.name), visible(&app.path), app.id))
            }
            Action::Windows(id) => {
                let app = self.app(id)?;
                Ok(format!("List visible window titles and positions for {}?\n{}", visible(&app.name), visible(&app.path)))
            }
            Action::Focus {app, window} => {
                let w = self.window(window)?;
                if *app != w.app.id { return Err(EXPIRED); }
                Ok(format!("Bring this existing window to the foreground?\n{} · {}\n{}", visible(&w.app.name),
                    visible(&w.target.title), visible(&w.app.path)))
            }
            Action::Invoke {window, observation, reference} => {
                let w = self.window(window)?;
                let button = self.button(window, observation, reference)?;
                if !button.invocable { return Err(EXPIRED); }
                Ok(format!("Bring {} to the foreground and press “{}” once? This can change app data.\n{}\n{}",
                    visible(&w.app.name), visible(&button.label), visible(&w.target.title), visible(&w.app.path)))
            }
            Action::Type {window, observation, reference, ..} | Action::Key {window, observation, reference, ..} => {
                let w = self.window(window)?;
                let control = self.button(window, observation, reference)?;
                let purpose = match request.action() {
                    Action::Type {text, ..} if control.editable =>
                        format!("Replace the entire field with {} characters? Existing text will be overwritten.", text.chars().count()),
                    Action::Key {key, modifiers, ..} if control.key_target => {
                        let chord = modifiers.iter().chain(std::iter::once(key)).cloned().collect::<Vec<_>>().join("+");
                        format!("Send {chord} once if this control has focus? This can change or submit data.")
                    }
                    _ => return Err(EXPIRED),
                };
                Ok(format!("{purpose}\n{} · {} · {}\n{}\n{}", visible(&w.app.name), reference,
                    visible(&control.label), visible(&w.target.title), visible(&w.app.path)))
            }
            Action::Point {window, observation, ..} | Action::Scroll {window, observation, ..}
                | Action::Drag {window, observation, ..} => {
                let w = self.window(window)?;
                let frame = self.frame(window, observation)?;
                let action = frame.description(request.action())?;
                Ok(format!("{action}\n{} · {}\n{}", visible(&w.app.name), visible(&w.target.title), visible(&w.app.path)))
            }
            Action::Inspect(id) | Action::Capture(id) => {
                let w = self.window(id)?;
                let purpose = if matches!(request.action(), Action::Capture(_)) {
                    "Capture a screenshot of this window? Check for private information before sharing."
                } else { "Read the visible accessibility labels and positions in this window?" };
                Ok(format!("{purpose}\n{} · {}\n{}", visible(&w.app.name), visible(&w.target.title), visible(&w.app.path)))
            }
            _ => Err(EXPIRED),
        }
    }
}

struct Prepared {
    value: Value,
    labels: Vec<String>,
    image: Option<Arc<RenderImage>>,
    directory: Directory,
    policy: SavedDesktopAssist,
}

struct Review {
    request: Arc<Request>,
    description: String,
    live: Arc<AtomicBool>,
    registered: Arc<AtomicBool>,
    shortcut_shown: bool,
    preparing: bool,
    sending: bool,
    preview: Option<Prepared>,
}
impl Drop for Review {
    fn drop(&mut self) { self.live.store(false, Ordering::Release); }
}

#[derive(Default)]
pub(super) struct DesktopTools {
    pub(super) allowed: bool,
    opt_in: bool,
    connected: bool,
    allow_focus: bool,
    allow_launch: bool,
    allow_buttons: bool,
    allow_input: bool,
    allow_pointer: bool,
    stopped: bool,
    serial: u64,
    directory: Directory,
    review: Option<Review>,
}

fn belongs(owner: &Owners, request: &Request) -> bool {
    let opened = owner.peer.opened();
    !owner.needs_recovery && owner.peer.terminal().is_none() && opened.verified_binding()
        && request.project() == opened.project && request.task() == opened.task
        && request.session_id() == opened.session_id
        && owner.owned_turn.as_deref() == Some(request.turn_id()) && request.current()
}

impl DesktopTools {
    pub(super) fn clear_review(&mut self) {
        self.allowed = false;
        self.opt_in = false;
    }
    pub(super) fn take_choice(&mut self) -> bool {
        let choice = self.allowed && self.opt_in;
        self.clear_review();
        choice
    }
    pub(super) fn connected(enabled: bool) -> Self {
        Self { connected: enabled, ..Self::default() }
    }
    pub(super) fn pending(&self) -> bool { self.review.is_some() }
    pub(super) fn revoke(&mut self) {
        self.review = None;
        self.allow_focus = false;
        self.allow_launch = false;
        self.allow_buttons = false;
        self.allow_input = false;
        self.allow_pointer = false;
        self.directory = Directory::default();
    }
    pub(super) fn stop(&mut self) {
        self.stopped = true;
        self.revoke();
    }
    pub(super) fn poll(&mut self, owner: &Owners, foreground: bool) -> bool {
        if !self.connected { return false; }
        let mut changed = false;
        if self.review.as_ref().is_some_and(|r| !r.live.load(Ordering::Acquire)) {
            self.stop();
            changed = true;
        }
        if let Some(review) = &mut self.review {
            let ready = review.registered.load(Ordering::Acquire);
            changed |= ready != review.shortcut_shown;
            review.shortcut_shown = ready;
        }
        if !foreground || self.stopped || self.review.as_ref().is_some_and(|r| !belongs(owner, &r.request)) {
            changed |= self.pending() || self.allow_focus || self.allow_buttons || self.allow_launch;
            self.revoke();
        }
        if !owner.owned_turn.as_ref().is_some_and(|t| self.directory.usable(t)) {
            self.directory = Directory::default();
        }
        let Some(request) = owner.peer.take_desktop_request() else { return changed };
        if !foreground || !belongs(owner, &request) { return changed; }
        match request.action() {
            Action::Release => {
                self.revoke();
                request.respond(Ok(json!({"released":true})));
                return true;
            }
            Action::Status => {
                // Never disclose saved approvals, paths, a different connection,
                // or the user's activity in response to a status query.
                request.respond(Ok(json!({"supported":true,"available":!self.stopped,
                    "enabled":!self.stopped,"stopped":self.stopped,"readOnly":!self.allow_focus && !self.allow_launch,
                    "launchAvailable":self.allow_launch,
                    "focusAvailable":self.allow_focus,"invokeAvailable":self.allow_focus && self.allow_buttons,
                    "inputAvailable":self.allow_focus && self.allow_input,"pointerAvailable":self.allow_focus && self.allow_pointer,
                    "approvalRequired":true})));
                return changed;
            }
            _ => {}
        }
        if self.stopped || self.pending() {
            request.respond(Err(STOPPED));
            return changed;
        }
        if !self.permits(request.action()) {
            request.respond(Err("This Desktop Assist action requires a separate choice in the active chat."));
            return changed;
        }
        let Ok(mut description) = self.directory.description(&request) else {
            request.respond(Err(EXPIRED));
            return changed;
        };
        if self.allow_launch && matches!(request.action(), Action::Apps) {
            description.push_str(" This includes registered programs that are not running.");
        }
        self.serial = self.serial.wrapping_add(1);
        let live = Arc::new(AtomicBool::new(true));
        self.review = Some(Review {
            request: Arc::new(request), description, registered: stop::listen(live.clone()),
            shortcut_shown: false, live,
            preparing: false, sending: false, preview: None,
        });
        true
    }
}

fn random_id() -> Read<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| STOPPED)?;
    Ok(format!("{:032x}", u128::from_be_bytes(bytes)))
}

include!("ordinary_assist_preview.rs");
include!("ordinary_assist_frame.rs");
include!("ordinary_assist_review.rs");
include!("ordinary_assist_controls.rs");
include!("ordinary_assist_action.rs");
