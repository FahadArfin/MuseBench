//! One approved key chord, only on the already focused UIA control. No
//! text synthesis, keyboard-layout translation, clipboard or focus changes.
use super::*;
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{
        GetAsyncKeyState, IsWindowEnabled, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, VIRTUAL_KEY,
        VK_BACK, VK_CONTROL, VK_DELETE, VK_DOWN, VK_END, VK_ESCAPE, VK_F5, VK_HOME,
        VK_LBUTTON, VK_LEFT, VK_LWIN, VK_MBUTTON, VK_MENU, VK_NEXT, VK_PRIOR,
        VK_RBUTTON, VK_RETURN, VK_RIGHT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
        VK_XBUTTON1, VK_XBUTTON2,
    },
    WindowsAndMessaging::{GetGUIThreadInfo, EVENT_OBJECT_FOCUS, GUITHREADINFO, MSG, PeekMessageW, PM_NOREMOVE},
};

thread_local! {
    static UNCHANGED: Cell<bool> = const { Cell::new(false) };
    // 0 = idle, 1 = installed, 2 = unhook failed. A failed unhook can
    // leave callbacks alive until the installing thread exits.
    static WATCH_STATE: Cell<u8> = const { Cell::new(0) };
}

// Only the selected app's focus events. Keep no focus history or event data.
unsafe extern "system" fn control_changed(
    _hook: HWINEVENTHOOK, _event: u32, _hwnd: HWND, _object: i32, _child: i32,
    _thread: u32, _when: u32,
) {
    let _ = UNCHANGED.try_with(|v| v.set(false));
}

pub(super) struct FocusWatch {
    hook: HWINEVENTHOOK,
    focus: HWND,
    // Out-of-context WinEvent callbacks and unhooking belong to the thread
    // that installed the hook. Keep the thread-local flag on that thread too.
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

unsafe fn native_focus(guard: &Guard) -> Result<HWND, &'static str> {
    guard.visible()?;
    let mut pid = 0;
    let thread = GetWindowThreadProcessId(guard.hwnd(), Some(&mut pid));
    if pid != guard.window.pid || thread == 0 { return Err(STALE); }
    let mut info = GUITHREADINFO {
        cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    GetGUIThreadInfo(thread, &mut info).map_err(|_| STALE)?;
    let focus = info.hwndFocus;
    if info.hwndActive != guard.hwnd() || focus.is_invalid() || !guard.owns(focus, false)
        || !IsWindowEnabled(focus).as_bool()
        || GetWindowThreadProcessId(focus, Some(&mut pid)) != thread || pid != guard.window.pid
        || !info.hwndCapture.0.is_null() || !info.hwndMenuOwner.0.is_null()
        || !info.hwndMoveSize.0.is_null() || info.flags.0 & !1 != 0
    {
        return Err(STALE);
    }
    Ok(focus)
}

impl FocusWatch {
    pub(super) unsafe fn begin(guard: &Guard) -> Result<Self, &'static str> {
        if WATCH_STATE.with(Cell::get) != 0 { return Err(UNAVAILABLE); }
        let focus = native_focus(guard)?;
        UNCHANGED.with(|v| v.set(true));
        let hook = SetWinEventHook(EVENT_OBJECT_FOCUS, EVENT_OBJECT_FOCUS, None,
            Some(control_changed), guard.window.pid, 0, WINEVENT_OUTOFCONTEXT);
        if hook.0.is_null() { return Err(UNAVAILABLE); }
        WATCH_STATE.with(|v| v.set(1));
        // Windows owns the hook until unhook or thread exit. The callback
        // carries no borrowed pointers and only touches thread-local state.
        let watch = Self { hook, focus, _thread: std::marker::PhantomData };
        if native_focus(guard)? != focus { return Err(STALE); }
        Ok(watch)
    }

    pub(super) unsafe fn verify(
        &self, guard: &Guard, client: &Client, element: &IUIAutomationElement, expected: &Node,
    ) -> Result<(), &'static str> {
        if !expected.key_target || native_focus(guard)? != self.focus
            || (expected.handle != 0 && expected.handle != self.focus.0 as isize)
            || !element.CurrentHasKeyboardFocus().map_err(|_| STALE)?.as_bool()
        {
            return Err(STALE);
        }
        guard.visible()?;
        let focused = client.api.GetFocusedElementBuildCache(&client.cache).map_err(|_| STALE)?;
        if !client.api.CompareElements(element, &focused).is_ok_and(|v| v.as_bool()) {
            return Err(STALE);
        }
        verify_node(guard, client, &focused, expected)?;
        if !focused.CurrentHasKeyboardFocus().map_err(|_| STALE)?.as_bool() {
            return Err(STALE);
        }
        Ok(())
    }

    pub(super) unsafe fn ready(
        &self, guard: &Guard, expected: &Node, chord: &Chord,
    ) -> Result<(), &'static str> {
        if !expected.key_target || native_focus(guard)? != self.focus || chord.busy() {
            return Err(STALE);
        }
        // PeekMessage dispatches pending nonqueued WinEvent callbacks on
        // the installing thread without removing queued application messages.
        let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
        if native_focus(guard)? != self.focus { return Err(STALE); }
        if !UNCHANGED.with(Cell::get) { return Err(STALE); }
        Ok(())
    }
}

impl Drop for FocusWatch {
    fn drop(&mut self) {
        let released = unsafe { UnhookWinEvent(self.hook).as_bool() };
        finish_watch(released);
    }
}

fn finish_watch(released: bool) {
    UNCHANGED.with(|v| v.set(false));
    // Never install a second hook on a thread with uncertain cleanup.
    WATCH_STATE.with(|v| v.set(if released { 0 } else { 2 }));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn failed_focus_unhook_prevents_reinstallation_on_owner_thread() {
    std::thread::spawn(|| {
        WATCH_STATE.with(|v| v.set(1));
        UNCHANGED.with(|v| v.set(true));
        finish_watch(false);
        assert_eq!(WATCH_STATE.with(Cell::get), 2);
        assert!(!UNCHANGED.with(Cell::get));
        finish_watch(true);
        assert_eq!(WATCH_STATE.with(Cell::get), 0);
    }).join().unwrap();
}

pub(super) struct Chord {
    key: VIRTUAL_KEY,
    events: Vec<INPUT>,
}

fn event(key: VIRTUAL_KEY, release: bool) -> INPUT {
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if (VK_PRIOR.0..=VK_DOWN.0).contains(&key.0) || key == VK_DELETE {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if release { flags |= KEYEVENTF_KEYUP; }
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT { wVk: key, dwFlags: flags, ..Default::default() },
        },
    }
}

impl Chord {
    pub(super) fn new(key: &str, modifiers: &[String]) -> Result<Self, &'static str> {
        if !Action::valid_key(key, modifiers) || modifiers.len() > 2 { return Err(STALE); }
        let key = match key {
            "Enter" => VK_RETURN, "Escape" => VK_ESCAPE, "Tab" => VK_TAB, "Space" => VK_SPACE,
            "ArrowUp" => VK_UP, "ArrowDown" => VK_DOWN, "ArrowLeft" => VK_LEFT,
            "ArrowRight" => VK_RIGHT, "Backspace" => VK_BACK, "Delete" => VK_DELETE,
            "Home" => VK_HOME, "End" => VK_END, "PageUp" => VK_PRIOR, "PageDown" => VK_NEXT,
            "F5" => VK_F5,
            "A" | "C" | "V" | "X" | "Z" | "Y" | "S" | "F" | "O" =>
                VIRTUAL_KEY(u16::from(key.as_bytes()[0])),
            _ => return Err(STALE),
        };
        let mut down = Vec::with_capacity(3);
        for modifier in modifiers {
            let code = match modifier.as_str() {
                "Ctrl" => VK_CONTROL,
                "Shift" if key != VK_DELETE => VK_SHIFT,
                _ => return Err(STALE),
            };
            if down.contains(&code) { return Err(STALE); }
            down.push(code);
        }
        down.push(key);
        let events = down.iter().map(|&k| event(k, false))
            .chain(down.iter().rev().map(|&k| event(k, true))).collect();
        Ok(Self { key, events })
    }

    unsafe fn busy(&self) -> bool {
        // Check only the requested key and keys/buttons that can alter it.
        [self.key, VK_SHIFT, VK_CONTROL, VK_MENU, VK_LWIN, VK_RWIN, VK_LBUTTON,
            VK_RBUTTON, VK_MBUTTON, VK_XBUTTON1, VK_XBUTTON2].into_iter()
            .any(|key| GetAsyncKeyState(i32::from(key.0)) < 0)
    }

    pub(super) unsafe fn deliver(self) -> Result<(), &'static str> {
        // One ordered batch. No retry, even if only a prefix was accepted.
        let size = std::mem::size_of::<INPUT>() as i32;
        let accepted = SendInput(&self.events, size) as usize;
        let count = self.events.len();
        if accepted == count { return Ok(()); }
        if (1..count).contains(&accepted) {
            // The mirrored suffix consists solely of releases for our own
            // accepted key-downs which have not yet received a key-up.
            let pending = accepted.min(count - accepted);
            let _ = SendInput(&self.events[count - pending..], size);
        }
        Err(UNCERTAIN)
    }
}
