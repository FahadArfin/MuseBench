//! WebView2 handles keyboard focus in its own child window. Its accelerator
//! callback is synchronous, so defer all navigation and focus changes to GPUI.
//! Only fixed workspace and live-tab commands cross that boundary.
use super::*;
use crate::ordinary_startup_view::shortcuts::native_composition;
use webview2_com::{AcceleratorKeyPressedEventHandler, FocusChangedEventHandler};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, VIRTUAL_KEY, VK_B, VK_CONTROL, VK_K, VK_LEFT, VK_LWIN, VK_MENU, VK_N,
    VK_OEM_COMMA, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_TAB,
};

#[derive(Clone, Copy)]
enum Command {
    CycleTab(i8),
    Chat(&'static str),
    Workspace(&'static str),
}

pub(super) struct Pending {
    command: Command,
    navigation: u64,
    history: u64,
    expires: Instant,
}

impl Pending {
    // Separate key presses can arrive between polls. Never extend the
    // original deadline or carry steps over a document change.
    fn queue(command: Command, state: &TabState, now: Instant) -> Self {
        let current = state.shortcut.as_ref().filter(|pending| {
            pending.navigation == state.navigation && pending.history == state.history_epoch
                && now < pending.expires
        });
        if let (Command::CycleTab(step), Some(previous)) = (command, current) {
            if let Command::CycleTab(steps) = previous.command {
                return Self {
                    command: Command::CycleTab(steps.saturating_add(step)),
                    ..*previous
                };
            }
        }
        Self {
            command, navigation: state.navigation, history: state.history_epoch,
            expires: now + Duration::from_millis(500),
        }
    }
}

fn command(key: u32, menu: bool) -> Option<Command> {
    let pressed = |k: VIRTUAL_KEY| unsafe { GetKeyState(i32::from(k.0)) < 0 };
    if pressed(VK_LWIN) || pressed(VK_RWIN) { return None; }
    let alt = menu || pressed(VK_MENU);
    let key = VIRTUAL_KEY(u16::try_from(key).ok()?);
    key_command(key, pressed(VK_CONTROL), pressed(VK_SHIFT), alt)
}

fn key_command(key: VIRTUAL_KEY, control: bool, shift: bool, alt: bool) -> Option<Command> {
    if key == VK_TAB && control && !alt {
        return Some(Command::CycleTab(if shift { -1 } else { 1 }));
    }
    if shift { return None; }
    match (control, alt, key) {
        (true, false, VK_K) => Some(Command::Chat("k")),
        (true, false, VK_N) => Some(Command::Chat("n")),
        (true, false, VK_B) => Some(Command::Workspace("ctrl-b")),
        (true, false, VK_OEM_COMMA) => Some(Command::Workspace("ctrl-,")),
        (false, true, VK_LEFT) => Some(Command::Workspace("alt-left")),
        (false, true, VK_RIGHT) => Some(Command::Workspace("alt-right")),
        _ => None,
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_tab_cycle_requires_ctrl_and_respects_shift() {
    assert!(matches!(key_command(VK_TAB, true, false, false), Some(Command::CycleTab(1))));
    assert!(matches!(key_command(VK_TAB, true, true, false), Some(Command::CycleTab(-1))));
    assert!(key_command(VK_TAB, false, false, false).is_none());
    assert!(key_command(VK_TAB, false, true, false).is_none());
    assert!(key_command(VK_TAB, true, false, true).is_none());
    assert!(key_command(VK_K, true, true, false).is_none());
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn personal_tab_cycle_batches_only_live_same_document_presses() {
    let now = Instant::now();
    let mut state = TabState::default();
    let forward = Command::CycleTab(1);
    let first = Pending::queue(forward, &state, now);
    let deadline = first.expires;
    state.shortcut = Some(first);
    let next = Pending::queue(forward, &state, now + Duration::from_millis(30));
    assert!(matches!(next.command, Command::CycleTab(2)));
    assert_eq!(next.expires, deadline);
    let reverse = Pending::queue(Command::CycleTab(-1), &state, now);
    assert!(matches!(reverse.command, Command::CycleTab(0)));
    assert!(matches!(Pending::queue(forward, &state, deadline).command, Command::CycleTab(1)));
    state.history_epoch += 1;
    assert!(matches!(Pending::queue(forward, &state, now).command, Command::CycleTab(1)));
    state.history_epoch = 0;
    state.navigation += 1;
    assert!(matches!(Pending::queue(forward, &state, now).command, Command::CycleTab(1)));
}

fn ready(kind: Kind, state: &TabState) -> bool {
    if !state.visible || state.closed || state.auth || state.expired || state.failed
        || state.loading || !state.committed_site || state.navigation == 0
    {
        return false;
    }
    match (kind.destination(), state.origin.as_str()) {
        (Some(PersonalDestination::Chat), "https://www.meta.ai" | "https://meta.ai") => true,
        (Some(PersonalDestination::Bot | PersonalDestination::Ideas | PersonalDestination::Goals),
            "https://muse.ai") => true,
        _ => false,
    }
}

pub(super) fn install(
    controller: &ICoreWebView2Controller, kind: Kind, tab: &Rc<RefCell<TabState>>,
    events: &Rc<RefCell<BrowserSignals>>,
) -> windows::core::Result<()> {
    let blurred = tab.clone();
    let tab = tab.clone();
    let events = events.clone();
    unsafe {
        controller.add_LostFocus(
            &FocusChangedEventHandler::create(Box::new(move |_, _| {
                if let Ok(mut state) = blurred.try_borrow_mut() { state.shortcut = None; }
                Ok(())
            })),
            &mut 0,
        )?;
        controller.add_AcceleratorKeyPressed(
            &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut event = COREWEBVIEW2_KEY_EVENT_KIND::default();
                args.KeyEventKind(&mut event)?;
                if !matches!(event, COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN
                    | COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN)
                {
                    return Ok(());
                }
                let mut key = 0;
                let mut status = COREWEBVIEW2_PHYSICAL_KEY_STATUS::default();
                args.VirtualKey(&mut key)?;
                args.PhysicalKeyStatus(&mut status)?;
                let Some(command) = command(key, status.IsMenuKeyDown.as_bool()) else { return Ok(()) };
                if native_composition() || status.IsKeyReleased.as_bool() { return Ok(()); }
                let Ok(mut state) = tab.try_borrow_mut() else { return Ok(()) };
                let Ok(events) = events.try_borrow() else { return Ok(()) };
                if !ready(kind, &state) || events.popup.is_some() || events.invalidate.is_some() {
                    return Ok(());
                }
                if matches!(command, Command::CycleTab(_))
                    && !matches!(kind, Kind::Destination(_) | Kind::Thread(_))
                {
                    return Ok(());
                }
                args.SetHandled(true)?;
                if !status.WasKeyDown.as_bool() && status.RepeatCount <= 1 {
                    state.shortcut = Some(Pending::queue(command, &state, Instant::now()));
                }
                Ok(())
            })),
            &mut 0,
        )?;
    }
    Ok(())
}

impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn personal_browser_route(&self, window: &Window, cx: &App) -> Option<browser_handoff::BrowserRoute> {
        if !self.personal_shortcut_ready(window) || self.personal_browser.profile_private()
            || self.personal_browser.history_search_open() { return None; }
        let pane = &self.personal_browser;
        let tab = pane.tab(pane.selected?)?;
        let state = tab.state.borrow();
        if !ready(tab.kind, &state) { return None; }
        let (controller, _, navigation) = pane.capture_surface(cx)?;
        Some(browser_handoff::BrowserRoute {
            view: tab.view.clone(), controller, navigation, generation: state.history_epoch, retained: None,
            target: self.keyboard.section_navigation.clone(),
        })
    }

    pub(super) fn personal_shortcut_ready(&self, window: &Window) -> bool {
        let b = &self.personal_browser;
        self.section == Section::Personal && !self.closing && !self.opening && !self.busy()
            && self.document_viewer.is_none() && !self.gallery.open() && !self.session_browser_open()
            && window.is_visible() && window.is_window_active() && !native_composition()
            && b.visible && !b.closing && !b.unknown && !b.preparing && b.creating.is_none()
            && b.settings_request.is_none() && b.tab(Kind::Account).is_none()
            && b.signals.borrow().popup.is_none() && b.signals.borrow().invalidate.is_none()
            && b.same_personal_profile(&self.saved.profile)
    }

    pub(super) fn personal_chat_shortcut(
        &mut self, key: &str, w: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        if !matches!(key, "k" | "n") || !self.personal_shortcut_ready(w) { return false; }
        let pane = &self.personal_browser;
        let Some(tab) = pane.selected.and_then(|kind| pane.tab(kind)) else { return false };
        {
            let s = tab.state.borrow();
            if !s.visible || s.closed || s.failed || s.auth || s.expired || s.loading || !s.committed_site {
                return false;
            }
        }
        match tab.kind.destination() {
            Some(PersonalDestination::Chat) => {
                let tool = if key == "k" { MetaTool::Search } else { MetaTool::NewChat };
                self.request_meta(meta::Action::Shortcut(tool), w, cx);
            }
            Some(_) => self.muse_chat_shortcut(key == "n", w, cx),
            None => return false,
        }
        true
    }

    pub(super) fn dispatch_personal_accelerator(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let pane = &self.personal_browser;
        let Some(tab) = pane.selected.and_then(|kind| pane.tab(kind)) else { return };
        let pending = tab.state.borrow_mut().shortcut.take();
        let Some(pending) = pending else { return };
        if Instant::now() >= pending.expires || !self.personal_shortcut_ready(w)
            || self.saved.profile.revalidate().is_err()
        {
            return;
        }
        let raw = tab.view.read(cx).raw();
        let mut visible = windows::core::BOOL::default();
        if unsafe { raw.controller().IsVisible(&mut visible) }.is_err() || !visible.as_bool() { return; }
        let Ok(url) = collection_document::source_url(&raw.webview()) else { return };
        {
            let s = tab.state.borrow();
            if !ready(tab.kind, &s) || s.navigation != pending.navigation
                || s.history_epoch != pending.history
                || musebench_core::personal_browser::display_origin(&url).as_ref() != Some(&s.origin)
            {
                return;
            }
        }
        match pending.command {
            Command::CycleTab(steps) => {
                self.cycle_personal_tab(steps, w, cx);
            }
            Command::Chat(key) => {
                if key == "k" && tab.kind.destination() != Some(PersonalDestination::Chat)
                    && raw.focus_parent().is_err()
                {
                    return;
                }
                self.personal_chat_shortcut(key, w, cx);
            }
            Command::Workspace(key) => {
                let Ok(key) = Keystroke::parse(key) else { return };
                if key.key != "b" && raw.focus_parent().is_err() { return; }
                self.workspace_shortcut(&key, w, cx);
            }
        }
    }
}
