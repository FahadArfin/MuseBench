//! Read-only, bounded fixture diagnostics. These are never input acceptance.
use gpui_kit::{component::input::TextareaState, *};
use std::{cell::RefCell, rc::Rc};

#[path = "composer_focus_snapshot.rs"]
mod snapshot;

#[derive(Default)]
pub(super) struct FocusDiagnostic {
    state: Rc<RefCell<State>>,
}

#[derive(Default)]
struct State {
    last: Option<(bool, bool, bool, bool)>,
    queued: bool,
    samples: u8,
}

impl FocusDiagnostic {
    pub(super) fn observe(
        &self,
        input: &Entity<TextareaState>,
        measured_child: bool,
        window: &Window,
        cx: &App,
    ) {
        let trigger = (
            input.read(cx).focus_handle(cx).is_focused(window),
            window.is_window_active(),
            window.is_a11y_active(),
            measured_child,
        );
        let mut state = self.state.borrow_mut();
        if state.queued || state.samples >= 16 || state.last == Some(trigger) {
            return;
        }
        state.last = Some(trigger);
        state.queued = true;
        state.samples += 1;
        let ordinal = state.samples;
        drop(state);
        let request_tree = snapshot::summarize(window.debug_a11y_tree_json().as_deref());
        let request_frame = request_tree
            .get("frameNumber")
            .and_then(serde_json::Value::as_u64);
        let state = self.state.clone();
        let input = input.downgrade();
        // Actual GPUI 0.3.11 scheduling runs next-frame callbacks before that
        // next draw. Read the latest COMPLETED a11y frame, never a partial child
        // prepaint. A preflight poll may enqueue before any intervening draw;
        // report frame advancement instead of asserting freshness.
        window.on_next_frame(move |window, cx| {
            state.borrow_mut().queued = false;
            let focused = input.upgrade().map(|input| {
                input.read(cx).focus_handle(cx).is_focused(window)
            });
            let tree = window.debug_a11y_tree_json();
            let tree = snapshot::summarize(tree.as_deref());
            let frame = tree.get("frameNumber").and_then(serde_json::Value::as_u64);
            eprintln!("fixture-composer-focus: {}", serde_json::json!({
                "schemaVersion": 1, "sample": ordinal,
                "boundary": "next-frame-entry-latest-completed", "measuredChildAtRequest": measured_child,
                "completedFrameAtRequest": request_frame,
                "completedFrameAdvancedSinceRequest": request_frame.zip(frame).map(|(before, after)| after > before),
                "inputFocusedAtRequest": trigger.0, "windowActiveAtRequest": trigger.1,
                "a11yActiveAtRequest": trigger.2,
                "inputFocusedNow": focused, "windowActiveNow": window.is_window_active(),
                "windowVisibleNow": window.is_visible(), "a11yActiveNow": window.is_a11y_active(),
                "completedFrame": tree, "ownedWindow": owned_window(window),
                "inputAcceptance": false
            }));
        });
    }
}

#[cfg(target_os = "windows")]
fn owned_window(window: &Window) -> serde_json::Value {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::Win32::{
        Foundation::HWND,
        UI::WindowsAndMessaging::{
            GetAncestor, GetForegroundWindow, GetGUIThreadInfo, GetWindowThreadProcessId, GA_ROOT,
            GUITHREADINFO,
        },
    };
    let Ok(handle) = HasWindowHandle::window_handle(window) else {
        return serde_json::Value::Null;
    };
    let RawWindowHandle::Win32(handle) = handle.as_raw() else {
        return serde_json::Value::Null;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut std::ffi::c_void);
    unsafe {
        let mut pid = 0;
        let thread = GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if thread == 0 || pid != std::process::id() {
            return serde_json::json!({"ownerVerified": false});
        }
        let mut info = GUITHREADINFO {
            cbSize: std::mem::size_of::<GUITHREADINFO>() as u32,
            ..Default::default()
        };
        // Query only this verified app window's thread, never thread 0 (the
        // foreground thread). No focus activation, input, attachment, or UIA call.
        let result = GetGUIThreadInfo(thread, &mut info);
        if let Err(error) = result {
            return serde_json::json!({"ownerVerified": true, "querySucceeded": false,
                "queryHresult": error.code().0, "foregroundIsOwnedWindow": GetForegroundWindow() == hwnd});
        }
        serde_json::json!({
            "ownerVerified": true, "querySucceeded": true,
            "foregroundIsOwnedWindow": GetForegroundWindow() == hwnd,
            "threadActiveIsOwnedWindow": info.hwndActive == hwnd,
            "threadFocusIsOwnedWindow": info.hwndFocus == hwnd,
            "threadFocusWithinOwnedWindow": !info.hwndFocus.0.is_null() && GetAncestor(info.hwndFocus, GA_ROOT) == hwnd,
            "threadHasFocusWindow": !info.hwndFocus.0.is_null(),
            "threadCaretWithinOwnedWindow": !info.hwndCaret.0.is_null() && GetAncestor(info.hwndCaret, GA_ROOT) == hwnd,
            "threadHasCaptureWindow": !info.hwndCapture.0.is_null(),
            "threadHasMenuOwner": !info.hwndMenuOwner.0.is_null()
        })
    }
}

#[cfg(not(target_os = "windows"))]
fn owned_window(_: &Window) -> serde_json::Value {
    serde_json::Value::Null
}
