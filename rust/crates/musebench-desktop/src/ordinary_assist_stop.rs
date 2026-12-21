//! Ctrl+Alt+Esc is reserved only during a pending review. Register on a
//! private thread so this never replaces the window's existing message loop.
use super::{Arc, AtomicBool, Duration, Instant, Ordering};
use windows::Win32::UI::{
    Input::KeyboardAndMouse::{MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey, VK_ESCAPE},
    WindowsAndMessaging::{MSG, PeekMessageW, PM_REMOVE, WM_HOTKEY},
};

pub(super) fn listen(live: Arc<AtomicBool>) -> Arc<AtomicBool> {
    const ID: i32 = 0x4d41;
    let ready = Arc::new(AtomicBool::new(false));
    let registered = ready.clone();
    let _ = std::thread::Builder::new().name("musebench-desktop-stop".into()).spawn(move || {
        let until = Instant::now() + Duration::from_secs(121);
        if !live.load(Ordering::Acquire) { return; }
        unsafe {
            if RegisterHotKey(None, ID, MOD_ALT | MOD_CONTROL | MOD_NOREPEAT, u32::from(VK_ESCAPE.0)).is_err() {
                return;
            }
            registered.store(true, Ordering::Release);
            while live.load(Ordering::Acquire) && Instant::now() < until {
                let mut msg = MSG::default();
                if PeekMessageW(&mut msg, None, WM_HOTKEY, WM_HOTKEY, PM_REMOVE).as_bool()
                    && msg.wParam.0 == ID as usize
                {
                    live.store(false, Ordering::Release);
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            registered.store(false, Ordering::Release);
            let _ = UnregisterHotKey(None, ID);
        }
    });
    ready
}
