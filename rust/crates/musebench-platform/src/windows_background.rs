//! Thread-bound Windows resources. No HWND escapes this owner, and no window is
//! shown by creation. Interactive tray/hotkey placement needs explicit fixture opt-in.
use crate::native_background::{NativeAction, NativeOptions, TrayMenu};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};

#[derive(Debug, Clone, Copy)]
pub struct NativeResourceUnavailable;

#[cfg(windows)]
mod native {
    use super::*;
    use crate::background::TrayCommand;
    use std::{collections::VecDeque, marker::PhantomData, rc::Rc};
    use windows::{
        core::{w, PCWSTR},
        Win32::{
            Foundation::{
                GetLastError, SetLastError, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, WPARAM,
            },
            UI::{
                Input::KeyboardAndMouse::{
                    RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, VK_F11,
                },
                Shell::{
                    Shell_NotifyIconW, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE,
                    NIM_MODIFY, NOTIFYICONDATAW,
                },
                WindowsAndMessaging::*,
            },
        },
    };
    const TRAY_CALLBACK: u32 = WM_APP + 71;
    const HOTKEY: i32 = 71;
    const CLOSE_TIMER: usize = 71;

    // The hidden tray owner is a system STATIC window, so it has no GPUI class
    // icon of its own. Load the executable's shared icon without owning a copy.
    pub(crate) fn shell_icon() -> windows::core::Result<HICON> {
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;

        unsafe {
            GetModuleHandleW(None)
                .and_then(|module| {
                    LoadImageW(
                        Some(module.into()),
                        PCWSTR(1 as _),
                        IMAGE_ICON,
                        GetSystemMetrics(SM_CXSMICON),
                        GetSystemMetrics(SM_CYSMICON),
                        LR_SHARED,
                    )
                })
                .map(|icon| HICON(icon.0))
                // Unit tests and other hosts may have no application icon.
                .or_else(|_| LoadIconW(None, IDI_APPLICATION))
        }
    }

    enum Callback {
        Popup,
        Action(NativeAction),
    }
    struct CallbackState {
        closing: Arc<AtomicBool>,
        original: WNDPROC,
        queue: VecDeque<Callback>,
        unknown: bool,
        menu_open: bool,
        tray_active: bool,
        shortcut_active: bool,
        destroyed: bool,
        #[cfg(test)]
        popup_close_seen: bool,
    }

    // Win32 returns zero both for a successful replacement of a zero value and
    // for failure. Clear and inspect the thread-local error to distinguish them.
    unsafe fn set_window_long(
        hwnd: HWND,
        index: WINDOW_LONG_PTR_INDEX,
        value: isize,
    ) -> Result<isize, ()> {
        unsafe {
            SetLastError(ERROR_SUCCESS);
        }
        let previous = unsafe { SetWindowLongPtrW(hwnd, index, value) };
        if previous == 0 && unsafe { GetLastError() } != ERROR_SUCCESS {
            Err(())
        } else {
            Ok(previous)
        }
    }

    fn callback_state_detached(destroyed: bool, restored: bool, cleared: bool) -> bool {
        destroyed || restored || cleared
    }

    unsafe extern "system" fn procedure(
        hwnd: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        // This pointer belongs to this thread, is installed only after allocation,
        // and is cleared before destruction. No references cross a Win32 call.
        let pointer = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *mut CallbackState;
        if pointer.is_null() {
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        // A posted WM_CLOSE must not invalidate the HWND behind the owner.
        // Only the owner tears down this hidden window.
        if message == WM_CLOSE {
            return LRESULT(0);
        }
        // If another same-thread caller destroys it, fence future use before
        // Windows can recycle the handle. The allocation remains owner-held.
        if message == WM_NCDESTROY {
            unsafe {
                (*pointer).destroyed = true;
            }
        }
        let closing = unsafe { (*pointer).closing.load(Ordering::Acquire) };
        if message == WM_TIMER && wparam.0 == CLOSE_TIMER {
            if closing && unsafe { (*pointer).menu_open } {
                #[cfg(test)]
                unsafe { (*pointer).popup_close_seen = true; }
                // EndMenu can fail if no menu is active yet. The owner timer
                // remains armed and retries while closing and menu_open hold.
                let _ = unsafe { EndMenu() };
            }
            return LRESULT(0);
        }
        if message == TRAY_CALLBACK || message == WM_HOTKEY {
            if closing || unsafe { (*pointer).unknown } {
                return LRESULT(0);
            }
            let callback = if message == WM_HOTKEY
                && wparam.0 == HOTKEY as usize
                && unsafe { (*pointer).shortcut_active }
            {
                Some(Callback::Action(NativeAction::OpenWindow))
            } else if message == TRAY_CALLBACK && wparam.0 == 1 && unsafe { (*pointer).tray_active }
            {
                match lparam.0 as u32 {
                    WM_LBUTTONUP | WM_RBUTTONUP => Some(Callback::Popup),
                    WM_LBUTTONDBLCLK => Some(Callback::Action(NativeAction::OpenWindow)),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(callback) = callback {
                unsafe {
                    if (*pointer).queue.len() < 64 {
                        (*pointer).queue.push_back(callback);
                    } else {
                        (*pointer).unknown = true;
                    }
                }
            }
            return LRESULT(0);
        }
        let original = unsafe { (*pointer).original };
        if original.is_some() {
            unsafe { CallWindowProcW(original, hwnd, message, wparam, lparam) }
        } else {
            unsafe { DefWindowProcW(hwnd, message, wparam, lparam) }
        }
    }

    pub struct WindowsBackground {
        hwnd: Option<HWND>,
        state: *mut CallbackState,
        tray: bool,
        shortcut: bool,
        menu: TrayMenu,
        catalog_available: bool,
        unknown: bool,
        _thread: PhantomData<Rc<()>>,
    }
    impl WindowsBackground {
        pub fn create(
            options: NativeOptions,
            closing: Arc<AtomicBool>,
        ) -> Result<Self, NativeResourceUnavailable> {
            // A hidden top-level owner supports notification-area popup foreground
            // behavior. No ShowWindow, focus, or placement occurs here.
            let hwnd = unsafe {
                CreateWindowExW(
                    WINDOW_EX_STYLE::default(),
                    w!("STATIC"),
                    w!("MuseBench background"),
                    WS_OVERLAPPED,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    None,
                    None,
                )
            }
            .map_err(|_| NativeResourceUnavailable)?;
            let state = Box::into_raw(Box::new(CallbackState {
                closing,
                original: None,
                queue: VecDeque::new(),
                unknown: false,
                menu_open: false,
                tray_active: false,
                shortcut_active: false,
                destroyed: false,
                #[cfg(test)]
                popup_close_seen: false,
            }));
            unsafe {
                if set_window_long(hwnd, GWLP_USERDATA, state as isize).is_err() {
                    let _ = DestroyWindow(hwnd);
                    drop(Box::from_raw(state));
                    return Err(NativeResourceUnavailable);
                }
                let previous =
                    match set_window_long(hwnd, GWLP_WNDPROC, procedure as *const () as isize) {
                        Ok(previous) if previous != 0 => previous,
                        Err(()) => {
                            // The failed WNDPROC replacement left the original
                            // procedure installed. It cannot call our allocation,
                            // even if either best-effort cleanup operation fails.
                            let _ = set_window_long(hwnd, GWLP_USERDATA, 0);
                            let _ = DestroyWindow(hwnd);
                            drop(Box::from_raw(state));
                            return Err(NativeResourceUnavailable);
                        }
                        Ok(_) => {
                            // The subclass was installed but its prior procedure is
                            // unavailable. Retain state unless the HWND is destroyed
                            // or its userdata is definitely cleared.
                            let cleared = set_window_long(hwnd, GWLP_USERDATA, 0).is_ok();
                            let destroyed = DestroyWindow(hwnd).is_ok();
                            if callback_state_detached(destroyed, false, cleared) {
                                drop(Box::from_raw(state));
                            }
                            return Err(NativeResourceUnavailable);
                        }
                    };
                (*state).original = Some(std::mem::transmute::<
                    isize,
                    unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT,
                >(previous));
            }
            let mut owner = Self {
                hwnd: Some(hwnd),
                state,
                tray: false,
                shortcut: false,
                menu: TrayMenu::default(),
                catalog_available: true,
                unknown: false,
                _thread: PhantomData,
            };
            if unsafe { SetTimer(Some(hwnd), CLOSE_TIMER, 25, None) } == 0 {
                owner.close();
                return Err(NativeResourceUnavailable);
            }
            if options.tray {
                let icon = shell_icon().map_err(|_| NativeResourceUnavailable)?;
                let mut data = owner.icon_data();
                data.hIcon = icon;
                data.uFlags = NIF_MESSAGE | NIF_ICON | NIF_TIP;
                data.uCallbackMessage = TRAY_CALLBACK;
                put_wide(&mut data.szTip, "MuseBench");
                owner.tray = unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool();
                // Version 0 callback encoding is deliberate and matches this owner.
                // NIM_SETVERSION is never called; no v4 layout is incorrectly decoded.
            }
            if options.shortcut {
                owner.shortcut = unsafe {
                    RegisterHotKey(
                        Some(hwnd),
                        HOTKEY,
                        MOD_ALT | MOD_CONTROL | MOD_NOREPEAT,
                        VK_F11.0 as u32,
                    )
                }
                .is_ok();
            }
            unsafe {
                (*state).tray_active = owner.tray;
                (*state).shortcut_active = owner.shortcut;
            }
            Ok(owner)
        }
        fn icon_data(&self) -> NOTIFYICONDATAW {
            NOTIFYICONDATAW {
                cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
                hWnd: self.hwnd.unwrap_or_default(),
                uID: 1,
                ..Default::default()
            }
        }
        pub fn tray_available(&self) -> bool {
            self.tray
        }
        pub fn shortcut_available(&self) -> bool {
            self.shortcut
        }
        pub fn unknown(&self) -> bool {
            self.unknown
                || !self.state.is_null()
                    && unsafe { (*self.state).unknown || (*self.state).destroyed }
        }
        pub(crate) fn catalog_available(&mut self, available: bool) {
            self.catalog_available = available;
        }
        pub fn update_menu(&mut self, menu: TrayMenu) -> bool {
            if !menu.valid()
                || self.hwnd.is_none()
                || self.state.is_null()
                || unsafe { (*self.state).destroyed }
            {
                return false;
            }
            self.menu = menu;
            if self.tray {
                let count = self.menu.unread_count;
                let tooltip = if count == 0 {
                    "MuseBench".to_string()
                } else {
                    format!(
                        "MuseBench — {count} unread {}",
                        if count == 1 { "chat" } else { "chats" }
                    )
                };
                let mut data = self.icon_data();
                data.uFlags = NIF_TIP;
                put_wide(&mut data.szTip, &tooltip);
                return unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) }.as_bool();
            }
            true
        }
        pub fn pump(&mut self) -> Vec<NativeAction> {
            if self.hwnd.is_none() || self.state.is_null() {
                return Vec::new();
            }
            if self.unknown() {
                self.unknown = true;
                return Vec::new();
            }
            let mut message = MSG::default();
            // Bound native queue drain too; a message flood cannot starve close.
            for _ in 0..128 {
                if !unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                    break;
                }
                // Preserve the thread's quit signal for its actual message loop.
                if message.message == WM_QUIT {
                    unsafe {
                        PostQuitMessage(message.wParam.0 as i32);
                    }
                    break;
                }
                unsafe {
                    let _ = TranslateMessage(&message);
                    DispatchMessageW(&message);
                }
            }
            if self.unknown() {
                self.unknown = true;
                unsafe { (*self.state).queue.clear(); }
                return Vec::new();
            }
            let callbacks = unsafe { std::mem::take(&mut (*self.state).queue) };
            let mut actions = Vec::new();
            for callback in callbacks {
                if self.unknown() || unsafe { (*self.state).closing.load(Ordering::Acquire) } {
                    return Vec::new();
                }
                match callback {
                    Callback::Action(action) => actions.push(action),
                    Callback::Popup => {
                        if let Some(action) = self.popup() {
                            actions.push(action);
                        }
                    }
                }
            }
            if self.unknown() || unsafe { (*self.state).closing.load(Ordering::Acquire) } {
                self.unknown |= unsafe { (*self.state).unknown || (*self.state).destroyed };
                return Vec::new();
            }
            actions
        }
        fn popup(&mut self) -> Option<NativeAction> {
            self.popup_with(
                build_menu,
                // Windows may deny foreground activation. A menu can still
                // return a command; popup_with rechecks lifetime after this call.
                |hwnd| { unsafe { let _ = SetForegroundWindow(hwnd); } },
                |menu, point, hwnd| unsafe {
                    TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON,
                        point.x, point.y, None, hwnd, None).0
                },
            )
        }
        // Win32 activation and tracking can dispatch nested messages. Keep the
        // lifetime checks around those calls, including in fault fixtures.
        fn popup_with(
            &mut self,
            build: impl FnOnce(&TrayMenu, bool) -> Result<Menu, ()>,
            activate: impl FnOnce(HWND),
            track: impl FnOnce(HMENU, POINT, HWND) -> i32,
        ) -> Option<NativeAction> {
            let hwnd = self.hwnd?;
            if unsafe { (*self.state).destroyed } {
                self.unknown = true;
                return None;
            }
            let mut menu = match build(&self.menu, self.catalog_available) {
                Ok(menu) => menu,
                Err(()) => {
                    self.unknown = true;
                    return None;
                }
            };
            let mut point = POINT::default();
            if unsafe { GetCursorPos(&mut point) }.is_err() {
                self.unknown = true;
                return None;
            }
            unsafe { (*self.state).menu_open = true; }
            activate(hwnd);
            // Foreground activation can dispatch messages synchronously.
            if unsafe { (*self.state).destroyed || (*self.state).closing.load(Ordering::Acquire) } {
                self.unknown |= unsafe { (*self.state).destroyed };
                unsafe { (*self.state).menu_open = false; }
                self.unknown |= !menu.destroy();
                return None;
            }
            let selected = track(menu.handle, point, hwnd);
            unsafe {
                (*self.state).menu_open = false;
            }
            // A failed cleanup leaves resource ownership uncertain. Do not
            // dispatch a selected action after that failure.
            if !menu.destroy() {
                self.unknown = true;
                return None;
            }
            if unsafe { (*self.state).destroyed } {
                self.unknown = true;
                return None;
            }
            if unsafe { (*self.state).closing.load(Ordering::Acquire) } {
                return None;
            }
            if selected <= 0 {
                return None;
            }
            menu.actions.get((selected - 1) as usize).cloned()
        }
        /// Called on the creating thread. All callback admission was fenced first.
        pub fn close(&mut self) -> bool {
            self.close_with(
                |hwnd, original| unsafe { set_window_long(hwnd, GWLP_WNDPROC, original).is_ok() },
                |hwnd| unsafe { set_window_long(hwnd, GWLP_USERDATA, 0).is_ok() },
                |hwnd| unsafe { DestroyWindow(hwnd).is_ok() },
            )
        }
        fn close_with(
            &mut self,
            restore: impl FnOnce(HWND, isize) -> bool,
            clear: impl FnOnce(HWND) -> bool,
            destroy: impl FnOnce(HWND) -> bool,
        ) -> bool {
            let Some(hwnd) = self.hwnd else {
                return !self.unknown;
            };
            unsafe {
                (*self.state).closing.store(true, Ordering::Release);
            }
            if unsafe { (*self.state).destroyed } {
                // Never use a stale HWND: Windows may already have assigned its
                // value to an unrelated window. WM_NCDESTROY ended callbacks.
                unsafe {
                    drop(Box::from_raw(self.state));
                }
                self.state = std::ptr::null_mut();
                self.hwnd = None;
                self.tray = false;
                self.shortcut = false;
                self.unknown = true;
                return false;
            }
            let mut confirmed = true;
            if self.shortcut {
                confirmed &= unsafe { UnregisterHotKey(Some(hwnd), HOTKEY) }.is_ok();
                self.shortcut = false;
            }
            if self.tray {
                confirmed &= unsafe { Shell_NotifyIconW(NIM_DELETE, &self.icon_data()) }.as_bool();
                self.tray = false;
            }
            confirmed &= unsafe { KillTimer(Some(hwnd), CLOSE_TIMER) }.is_ok();
            unsafe {
                let original = (*self.state)
                    .original
                    .map_or(0, |procedure| procedure as *const () as isize);
                let restored = restore(hwnd, original);
                let cleared = clear(hwnd);
                let destroyed = destroy(hwnd);
                confirmed &= restored && cleared && destroyed;
                // If all three operations failed, Windows may still call our
                // procedure with this pointer. Retain its allocation rather
                // than exposing a dangling callback; the owner reports unknown.
                if callback_state_detached(destroyed, restored, cleared) {
                    drop(Box::from_raw(self.state));
                }
            }
            self.state = std::ptr::null_mut();
            self.hwnd = None;
            self.unknown |= !confirmed;
            confirmed
        }
    }
    impl Drop for WindowsBackground {
        fn drop(&mut self) {
            self.close();
        }
    }
    fn put_wide<const N: usize>(target: &mut [u16; N], value: &str) {
        for (slot, unit) in target
            .iter_mut()
            .take(N.saturating_sub(1))
            .zip(value.encode_utf16())
        {
            *slot = unit;
        }
    }
    struct Menu {
        handle: HMENU,
        actions: Vec<NativeAction>,
        armed: bool,
    }
    impl Menu {
        fn destroy(&mut self) -> bool {
            if !self.armed { return true; }
            self.armed = false;
            unsafe { DestroyMenu(self.handle) }.is_ok()
        }
    }
    impl Drop for Menu {
        fn drop(&mut self) {
            let _ = self.destroy();
        }
    }
    fn item(menu: HMENU, label: &str, flags: MENU_ITEM_FLAGS, id: usize) -> Result<(), ()> {
        let wide: Vec<u16> = label.encode_utf16().chain(Some(0)).collect();
        unsafe { AppendMenuW(menu, flags, id, PCWSTR(wide.as_ptr())) }.map_err(|_| ())
    }
    fn action(
        menu: HMENU,
        label: &str,
        value: NativeAction,
        actions: &mut Vec<NativeAction>,
        flags: MENU_ITEM_FLAGS,
    ) -> Result<(), ()> {
        actions.push(value);
        item(menu, label, flags, actions.len())
    }
    fn section(
        menu: HMENU,
        rows: &[crate::native_background::TrayRow],
        initial: usize,
        more: &str,
        actions: &mut Vec<NativeAction>,
    ) -> Result<(), ()> {
        for row in rows.iter().take(initial) {
            action(
                menu,
                &row.label,
                NativeAction::Tray {
                    command: TrayCommand::OpenChat {
                        task_id: row.task_id.clone(),
                        activity_ids: row.activity_ids.clone(),
                    },
                },
                actions,
                MF_STRING,
            )?;
        }
        if rows.len() > initial {
            let sub = unsafe { CreatePopupMenu() }.map_err(|_| ())?;
            if item(menu, more, MF_POPUP, sub.0 as usize).is_err() {
                // The unattached submenu is ours. Return failure even when
                // destruction fails so the caller fences the background owner.
                let _ = unsafe { DestroyMenu(sub) };
                return Err(());
            }
            for row in rows.iter().skip(initial) {
                action(
                    sub,
                    &row.label,
                    NativeAction::Tray {
                        command: TrayCommand::OpenChat {
                            task_id: row.task_id.clone(),
                            activity_ids: row.activity_ids.clone(),
                        },
                    },
                    actions,
                    MF_STRING,
                )?;
            }
        }
        Ok(())
    }
    fn build_menu(value: &TrayMenu, catalog_available: bool) -> Result<Menu, ()> {
        let mut menu = Menu {
            handle: unsafe { CreatePopupMenu() }.map_err(|_| ())?,
            actions: Vec::new(),
            armed: true,
        };
        let root = menu.handle;
        if !catalog_available {
            item(root, "Saved chats unavailable", MF_DISABLED, 0)?;
        } else {
            item(root, "Unread", MF_DISABLED, 0)?;
            if value.unread.is_empty() {
                item(root, "No unread chats", MF_DISABLED, 0)?;
            }
            section(root, &value.unread, 5, "More unread", &mut menu.actions)?;
            if value.unread_omitted > 0 {
                item(
                    root,
                    &format!("{} additional unread chats", value.unread_omitted),
                    MF_DISABLED,
                    0,
                )?;
            }
            item(root, "", MF_SEPARATOR, 0)?;
            item(root, "Recent", MF_DISABLED, 0)?;
            if value.recent.is_empty() {
                item(root, "No recent chats", MF_DISABLED, 0)?;
            }
            section(root, &value.recent, 3, "More", &mut menu.actions)?;
            if value.recent_omitted > 0 {
                item(root, "Showing the latest 20 recent chats", MF_DISABLED, 0)?;
            }
        }
        item(root, "", MF_SEPARATOR, 0)?;
        action(
            root,
            "New Chat",
            NativeAction::Tray {
                command: TrayCommand::NewChat,
            },
            &mut menu.actions,
            MF_STRING,
        )?;
        action(
            root,
            "Send Feedback",
            NativeAction::Tray {
                command: TrayCommand::Feedback,
            },
            &mut menu.actions,
            MF_STRING,
        )?;
        let settings = unsafe { CreatePopupMenu() }.map_err(|_| ())?;
        if item(root, "Settings", MF_POPUP, settings.0 as usize).is_err() {
            // Ownership transfers only after successful attachment. The error
            // also fences the caller if this cleanup attempt fails.
            let _ = unsafe { DestroyMenu(settings) };
            return Err(());
        }
        action(
            settings,
            "Notification settings…",
            NativeAction::Tray {
                command: TrayCommand::Settings,
            },
            &mut menu.actions,
            MF_STRING,
        )?;
        action(
            settings,
            "Keep running in background",
            NativeAction::SetBackground {
                enabled: !value.background_enabled,
            },
            &mut menu.actions,
            if value.background_enabled {
                MF_CHECKED
            } else {
                MF_STRING
            },
        )?;
        item(root, "", MF_SEPARATOR, 0)?;
        action(
            root,
            "Open MuseBench",
            NativeAction::OpenWindow,
            &mut menu.actions,
            MF_STRING,
        )?;
        action(
            root,
            "Exit",
            NativeAction::Quit,
            &mut menu.actions,
            MF_STRING,
        )?;
        Ok(menu)
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        #[test]
        fn explicit_menu_cleanup_releases_the_handle_once() {
            let mut menu = build_menu(&TrayMenu::default(), true).unwrap();
            let handle = menu.handle;
            assert!(unsafe { IsMenu(handle) }.as_bool());
            assert!(menu.destroy());
            assert!(!unsafe { IsMenu(handle) }.as_bool());
            assert!(menu.destroy());
        }
        #[test]
        fn callback_state_is_retained_if_detach_and_destroy_all_fail() {
            assert!(!callback_state_detached(false, false, false));
            assert!(callback_state_detached(true, false, false));
            assert!(callback_state_detached(false, true, false));
            assert!(callback_state_detached(false, false, true));
        }
        #[test]
        fn foreground_destruction_releases_menu_without_tracking() {
            use std::cell::Cell;
            let mut owner = WindowsBackground::create(
                NativeOptions::hidden(), Arc::new(AtomicBool::new(false))).unwrap();
            let handle = Cell::new(HMENU::default());
            let result = owner.popup_with(
                |value, available| {
                    let menu = build_menu(value, available)?;
                    handle.set(menu.handle);
                    Ok(menu)
                },
                |hwnd| unsafe { DestroyWindow(hwnd).unwrap(); },
                |_, _, _| panic!("tracking a destroyed owner"),
            );
            assert!(result.is_none());
            assert!(!unsafe { IsMenu(handle.get()) }.as_bool());
            assert!(owner.unknown());
            assert!(!unsafe { (*owner.state).menu_open });
            assert!(!owner.close());
        }
        #[test]
        fn failed_detach_keeps_callback_alive_until_window_destroyed() {
            let mut owner = WindowsBackground::create(
                NativeOptions::hidden(), Arc::new(AtomicBool::new(false))).unwrap();
            let hwnd = owner.hwnd.unwrap();
            let state = owner.state;
            assert!(!owner.close_with(|_, _| false, |_| false, |_| false));
            assert!(owner.unknown());
            unsafe {
                assert_eq!(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut CallbackState, state);
                assert!((*state).closing.load(Ordering::Acquire));
                procedure(hwnd, WM_TIMER, WPARAM(CLOSE_TIMER), LPARAM(0));
                DestroyWindow(hwnd).unwrap();
                assert!((*state).destroyed);
                drop(Box::from_raw(state));
            }
        }
        #[test]
        fn closing_cancels_nested_popup_without_dispatch() {
            use std::time::Duration;
            let closing = Arc::new(AtomicBool::new(false));
            let mut owner = WindowsBackground::create(NativeOptions::hidden(), closing.clone()).unwrap();
            let hwnd_value = owner.hwnd.unwrap().0 as usize;
            let worker = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(100));
                closing.store(true, Ordering::Release);
                unsafe {
                    let hwnd = HWND(hwnd_value as *mut _);
                    let _ = PostMessageW(Some(hwnd), WM_TIMER, WPARAM(CLOSE_TIMER), LPARAM(0));
                    let _ = PostMessageW(Some(hwnd), WM_CANCELMODE, WPARAM(0), LPARAM(0));
                }
            });
            let result = owner.popup_with(build_menu, |_| {}, |menu, _, hwnd| unsafe {
                TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON,
                    -32000, -32000, None, hwnd, None).0
            });
            worker.join().unwrap();
            assert!(result.is_none());
            assert!(unsafe { (*owner.state).popup_close_seen }, "nested timer was not delivered");
            assert!(!unsafe { (*owner.state).menu_open });
            assert!(owner.close());
        }
        #[test]
        fn closing_during_activation_never_tracks_or_dispatches() {
            use std::cell::Cell;
            let closing = Arc::new(AtomicBool::new(false));
            let mut owner = WindowsBackground::create(NativeOptions::hidden(), closing.clone()).unwrap();
            let handle = Cell::new(HMENU::default());
            let result = owner.popup_with(
                |value, available| {
                    let menu = build_menu(value, available)?;
                    handle.set(menu.handle);
                    Ok(menu)
                },
                |_| closing.store(true, Ordering::Release),
                |_, _, _| panic!("tracking after cancellation"),
            );
            assert!(result.is_none());
            assert!(!unsafe { IsMenu(handle.get()) }.as_bool());
            assert!(!unsafe { (*owner.state).menu_open });
            assert!(owner.close());
        }

        #[test]
        fn detach_failure_matrix_keeps_callback_until_disconnected() {
            // Each successful operation is performed on a disposable hidden
            // owner. Failed operations are injected without changing Windows.
            for mask in 0..8 {
                let restore_ok = mask & 1 != 0;
                let clear_ok = mask & 2 != 0;
                let destroy_ok = mask & 4 != 0;
                let mut owner = WindowsBackground::create(
                    NativeOptions::hidden(), Arc::new(AtomicBool::new(false))).unwrap();
                let hwnd = owner.hwnd.unwrap();
                let state = owner.state;
                let confirmed = owner.close_with(
                    |h, original| restore_ok && unsafe { set_window_long(h, GWLP_WNDPROC, original).is_ok() },
                    |h| clear_ok && unsafe { set_window_long(h, GWLP_USERDATA, 0).is_ok() },
                    |h| destroy_ok && unsafe { DestroyWindow(h).is_ok() },
                );
                assert_eq!(confirmed, mask == 7);
                if !destroy_ok {
                    if !restore_ok && !clear_ok {
                        unsafe {
                            assert_eq!(GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut CallbackState, state);
                            assert!((*state).closing.load(Ordering::Acquire));
                            DestroyWindow(hwnd).unwrap();
                            assert!((*state).destroyed);
                            drop(Box::from_raw(state));
                        }
                    } else {
                        unsafe { DestroyWindow(hwnd).unwrap(); }
                    }
                }
            }
        }

        #[test]
        fn close_message_does_not_destroy_hidden_owner() {
            let closing = Arc::new(AtomicBool::new(false));
            let mut owner = WindowsBackground::create(NativeOptions::hidden(), closing).unwrap();
            unsafe {
                PostMessageW(owner.hwnd, WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
            }
            assert!(owner.pump().is_empty());
            assert!(!owner.unknown());
            assert!(owner.close());
        }
        #[test]
        fn pump_preserves_quit_exit_code() {
            let closing = Arc::new(AtomicBool::new(false));
            let mut owner = WindowsBackground::create(NativeOptions::hidden(), closing).unwrap();
            unsafe { PostQuitMessage(-37); }
            assert!(owner.pump().is_empty());
            let mut message = MSG::default();
            assert!(unsafe { PeekMessageW(&mut message, None, WM_QUIT, WM_QUIT, PM_REMOVE) }.as_bool());
            assert_eq!(message.message, WM_QUIT);
            assert_eq!(message.wParam.0 as i32, -37);
            assert!(owner.close());
        }
        #[test]
        fn external_destruction_fences_stale_handle() {
            let closing = Arc::new(AtomicBool::new(false));
            let mut owner = WindowsBackground::create(NativeOptions::hidden(), closing).unwrap();
            unsafe {
                DestroyWindow(owner.hwnd.unwrap()).unwrap();
            }
            assert!(owner.unknown());
            assert!(owner.pump().is_empty());
            assert!(!owner.close());
        }
        #[test]
        fn messages_for_unregistered_shortcut_never_mint_native_actions() {
            let closing = Arc::new(AtomicBool::new(false));
            let mut owner = WindowsBackground::create(NativeOptions::hidden(), closing).unwrap();
            unsafe {
                PostMessageW(owner.hwnd, WM_HOTKEY, WPARAM(HOTKEY as usize), LPARAM(0)).unwrap();
            }
            assert!(owner.pump().is_empty());
            assert!(owner.close());
        }
        #[test]
        fn overflow_fences_queued_and_future_actions() {
            let closing = Arc::new(AtomicBool::new(false));
            let mut owner = WindowsBackground::create(NativeOptions::hidden(), closing).unwrap();
            // Exercise callback admission without registering a real global shortcut.
            unsafe {
                (*owner.state).shortcut_active = true;
                for _ in 0..65 {
                    procedure(owner.hwnd.unwrap(), WM_HOTKEY, WPARAM(HOTKEY as usize), LPARAM(0));
                }
            }
            assert!(owner.unknown());
            assert!(owner.pump().is_empty());
            unsafe {
                procedure(owner.hwnd.unwrap(), WM_HOTKEY, WPARAM(HOTKEY as usize), LPARAM(0));
            }
            assert!(owner.pump().is_empty());
            owner.close();
        }
        #[test]
        fn cancellation_discards_queued_actions_and_owner_closes() {
            let closing = Arc::new(AtomicBool::new(false));
            let mut owner = WindowsBackground::create(NativeOptions::hidden(), closing.clone()).unwrap();
            unsafe {
                (*owner.state).queue.push_back(Callback::Action(NativeAction::OpenWindow));
            }
            closing.store(true, Ordering::Release);
            assert!(owner.pump().is_empty());
            assert!(owner.close());
            assert!(owner.pump().is_empty());
        }
    }
}
#[cfg(windows)]
pub use native::WindowsBackground;
#[cfg(windows)]
pub(crate) use native::shell_icon;

#[cfg(not(windows))]
pub struct WindowsBackground;
#[cfg(not(windows))]
impl WindowsBackground {
    pub fn create(_: NativeOptions, _: Arc<AtomicBool>) -> Result<Self, NativeResourceUnavailable> {
        Err(NativeResourceUnavailable)
    }
    pub fn tray_available(&self) -> bool {
        false
    }
    pub fn shortcut_available(&self) -> bool {
        false
    }
    pub fn update_menu(&mut self, _: TrayMenu) -> bool {
        false
    }
    pub fn pump(&mut self) -> Vec<NativeAction> {
        Vec::new()
    }
    pub fn unknown(&self) -> bool {
        false
    }
    pub fn close(&mut self) -> bool {
        true
    }
}
