//! Windows notification-area owner for one ordinary workspace. The Shell supplies every action.
use crate::{
    native_background::{NativeAction, NativeOptions, TrayMenu},
    windows_background::WindowsBackground,
};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::{self, Receiver, TryRecvError},
    Arc, Mutex,
};
use std::{
    thread,
    time::{Duration, Instant},
};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::WindowsAndMessaging::{
    GetWindowThreadProcessId, IsWindowVisible, ShowWindow, SW_HIDE, SW_SHOW,
};

#[link(name = "user32")]
unsafe extern "system" {
    fn GetThreadDesktop(id: u32) -> isize;
    fn GetProcessWindowStation() -> isize;
    fn OpenInputDesktop(flags: u32, inherit: i32, access: u32) -> isize;
    fn GetUserObjectInformationW(
        handle: isize,
        index: u32,
        data: *mut u16,
        bytes: u32,
        needed: *mut u32,
    ) -> i32;
    fn CloseDesktop(handle: isize) -> i32;
}
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetCurrentThreadId() -> u32;
}
fn object_name(handle: isize) -> Option<String> {
    let mut bytes = [0u16; 256];
    let mut used = 0;
    if handle == 0
        || unsafe { GetUserObjectInformationW(handle, 2, bytes.as_mut_ptr(), 512, &mut used) } == 0
    {
        return None;
    }
    String::from_utf16(&bytes[..bytes.iter().position(|v| *v == 0)?]).ok()
}
pub(crate) fn on_interactive_desktop() -> bool {
    if !object_name(unsafe { GetProcessWindowStation() })
        .is_some_and(|s| s.eq_ignore_ascii_case("WinSta0"))
    {
        return false;
    }
    let shell = unsafe { windows::Win32::UI::WindowsAndMessaging::GetShellWindow() };
    if shell.is_invalid() {
        return false;
    }
    let shell_thread = unsafe { GetWindowThreadProcessId(shell, None) };
    if shell_thread == 0 {
        return false;
    }
    let own = object_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) });
    let shell_desktop = object_name(unsafe { GetThreadDesktop(shell_thread) });
    own.as_ref()
        .zip(shell_desktop.as_ref())
        .is_some_and(|(own, shell)| own.eq_ignore_ascii_case(shell))
}
/// Only the GPUI owner thread may change the visibility of its own window.
pub fn set_window_open(raw: usize, open: bool) -> bool {
    let hwnd = HWND(raw as *mut _);
    if hwnd.is_invalid()
        || unsafe { GetWindowThreadProcessId(hwnd, None) } != unsafe { GetCurrentThreadId() }
    {
        return false;
    }
    unsafe {
        let _ = ShowWindow(hwnd, if open { SW_SHOW } else { SW_HIDE });
        IsWindowVisible(hwnd).as_bool() == open
    }
}
pub enum TrayEvent {
    Ready,
    Action { generation: u64, action: NativeAction },
    Unavailable,
}
// A full or disconnected event queue makes the tray unusable. Latch the
// failure before returning so the owner can restore a hidden window.
fn deliver_action(sender: &mpsc::SyncSender<TrayEvent>, failed: &AtomicBool, generation: u64, action: NativeAction) -> bool {
    if sender.try_send(TrayEvent::Action { generation, action }).is_err() {
        failed.store(true, Ordering::Release);
        return false;
    }
    true
}
// The menu mutex also serializes close with updates and event polling.
type PendingMenu = Mutex<Option<(u64, TrayMenu, bool)>>;
fn queue_menu(close: &AtomicBool, next: &PendingMenu, generation: u64, menu: TrayMenu, available: bool) -> bool {
    if !menu.valid() { return false; }
    let Ok(mut pending) = next.lock() else { return false; };
    if close.load(Ordering::Acquire) { return false; }
    *pending = Some((generation, menu, available));
    true
}
fn close_menu(close: &AtomicBool, next: &PendingMenu) {
    let mut pending = next.lock().unwrap_or_else(|e| e.into_inner());
    close.store(true, Ordering::Release);
    *pending = None;
}
pub struct OrdinaryTray {
    close: Arc<AtomicBool>,
    next: Arc<PendingMenu>,
    events: Receiver<TrayEvent>,
    failed: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
    cleanup_ok: Arc<AtomicBool>,
}
impl OrdinaryTray {
    pub fn start() -> Option<Self> {
        if !on_interactive_desktop() {
            return None;
        }
        Self::spawn(true)
    }
    #[cfg(feature = "private-window-tests")]
    pub fn start_private_fixture() -> Option<Self> {
        let name = object_name(unsafe { GetThreadDesktop(GetCurrentThreadId()) })?;
        let tag = name.strip_prefix("MuseBenchProbe")?;
        if tag.len() != 32
            || !tag.bytes().all(|b| b.is_ascii_hexdigit())
            || std::env::var("MUSEBENCH_PROBE_DESKTOP").ok().as_deref() != Some(&name)
        {
            return None;
        }
        let input = unsafe { OpenInputDesktop(0, 0, 1) };
        if input == 0 {
            return None;
        }
        let different = object_name(input).is_some_and(|active| active != name);
        unsafe {
            CloseDesktop(input);
        }
        if !different {
            return None;
        }
        Self::spawn(false)
    }
    fn spawn(physical: bool) -> Option<Self> {
        let (send, events) = mpsc::sync_channel(32);
        let close = Arc::new(AtomicBool::new(false));
        let closing = close.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let worker_failed = failed.clone();
        // Creation can fail after partially acquiring native resources.
        // Only a completed close can attest to cleanup.
        let cleanup_ok = Arc::new(AtomicBool::new(false));
        let worker_cleanup = cleanup_ok.clone();
        let next = Arc::new(Mutex::new(None));
        let menu = Arc::clone(&next);
        let worker = thread::Builder::new()
            .name("musebench-workspace-tray".into())
            .spawn(move || {
                let options = NativeOptions {
                    tray: physical,
                    shortcut: false,
                };
                let Ok(mut shell) = WindowsBackground::create(options, closing.clone()) else {
                    worker_failed.store(true, Ordering::Release);
                    return;
                };
                if (physical && !shell.tray_available()) || send.try_send(TrayEvent::Ready).is_err()
                {
                    worker_failed.store(true, Ordering::Release);
                    worker_cleanup.store(shell.close(), Ordering::Release);
                    return;
                }
                shell.catalog_available(false);
                let mut last = TrayMenu::default();
                let mut generation = 0;
                let mut checked = Instant::now();
                while !closing.load(Ordering::Acquire) {
                    let replacement = menu.lock().ok().and_then(|mut m| m.take());
                    if replacement.is_some() || checked.elapsed() >= Duration::from_secs(3) {
                        let pending_generation = if let Some((id, m, available)) = replacement {
                            shell.catalog_available(available);
                            last = m;
                            Some(id)
                        } else { None };
                        if !shell.update_menu(last.clone()) {
                            break;
                        }
                        if let Some(id) = pending_generation { generation = id; }
                        checked = Instant::now();
                    }
                    let mut delivered = true;
                    for action in shell.pump() {
                        if closing.load(Ordering::Acquire) { break; }
                        if !deliver_action(&send, &worker_failed, generation, action) {
                            delivered = false;
                            break;
                        }
                    }
                    if !delivered || shell.unknown() {
                        break;
                    }
                    thread::park_timeout(Duration::from_millis(80));
                }
                if !closing.load(Ordering::Acquire) {
                    worker_failed.store(true, Ordering::Release);
                }
                worker_cleanup.store(shell.close(), Ordering::Release);
            })
            .ok()?;
        Some(Self {
            close,
            next,
            events,
            failed,
            worker: Some(worker),
            cleanup_ok,
        })
    }
    pub fn update(&self, generation: u64, menu: TrayMenu, available: bool) {
        if queue_menu(&self.close, &self.next, generation, menu, available) {
            if let Some(w) = &self.worker { w.thread().unpark(); }
        }
    }
    pub fn poll(&self) -> Option<TrayEvent> {
        // Linearize receipt with close. A returned action was accepted before close.
        let _gate = match self.next.lock() {
            Ok(guard) => guard,
            Err(_) => {
                self.failed.store(true, Ordering::Release);
                return Some(TrayEvent::Unavailable);
            }
        };
        // Failure preempts queued actions and stays visible while retirement completes.
        if self.failed.load(Ordering::Acquire) { return Some(TrayEvent::Unavailable); }
        if self.close.load(Ordering::Acquire) { return None; }
        match self.events.try_recv() {
            Ok(v) => Some(v),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                self.failed.store(true, Ordering::Release);
                Some(TrayEvent::Unavailable)
            },
        }
    }
    pub fn request_close(&self) {
        close_menu(&self.close, &self.next);
        if let Some(w) = &self.worker {
            w.thread().unpark();
        }
    }
    pub fn joined(&mut self) -> bool {
        if self.worker.as_ref().is_some_and(|w| !w.is_finished()) {
            return false;
        }
        if let Some(w) = self.worker.take() {
            if w.join().is_err() {
                self.cleanup_ok.store(false, Ordering::Release);
                self.failed.store(true, Ordering::Release);
            }
        }
        true
    }
    pub fn cleanup_confirmed(&self) -> bool {
        self.worker.is_none() && self.cleanup_ok.load(Ordering::Acquire)
    }
}
impl Drop for OrdinaryTray {
    fn drop(&mut self) {
        self.request_close();
    }
}

#[cfg(test)]
pub(crate) fn check_private_visibility_and_retirement() {
    use windows::{core::w, Win32::UI::WindowsAndMessaging::*};
    #[link(name = "user32")]
    unsafe extern "system" {
        fn CreateDesktopW(
            name: *const u16,
            device: *const u16,
            mode: *const std::ffi::c_void,
            flags: u32,
            access: u32,
            security: *const std::ffi::c_void,
        ) -> isize;
        fn SetThreadDesktop(desktop: isize) -> i32;
    }
    let mut entropy = [0; 16];
    getrandom::fill(&mut entropy).unwrap();
    let name = format!("MuseBenchTrayFixture{entropy:x?}").replace([' ', ',', '[', ']'], "");
    let name: Vec<_> = name.encode_utf16().chain(Some(0)).collect();
    let private = unsafe {
        CreateDesktopW(
            name.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            0,
            0x1ff,
            std::ptr::null(),
        )
    };
    assert_ne!(private, 0);
    let result = thread::spawn(move || {
        assert_ne!(unsafe { SetThreadDesktop(private) }, 0);
        assert!(!on_interactive_desktop());
        assert!(OrdinaryTray::start().is_none());
        let hwnd = unsafe {
            CreateWindowExW(
                WINDOW_EX_STYLE::default(),
                w!("STATIC"),
                w!("MuseBench private fixture"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                50,
                50,
                None,
                None,
                None,
                None,
            )
        }
        .unwrap();
        let own = hwnd.0 as usize;
        assert!(set_window_open(own, true));
        assert!(set_window_open(own, false));
        assert!(set_window_open(own, true));
        let closing = Arc::new(AtomicBool::new(false));
        let mut shell = WindowsBackground::create(NativeOptions::hidden(), closing).unwrap();
        assert!(shell.update_menu(TrayMenu::default()));
        assert!(shell.pump().is_empty());
        assert!(shell.close());
        unsafe { DestroyWindow(hwnd) }.unwrap();
        assert!(!set_window_open(own, true));
    })
    .join();
    assert_ne!(unsafe { CloseDesktop(private) }, 0);
    result.unwrap();
}

#[cfg(test)]
#[test]
fn unavailable_preempts_full_queue_and_remains_during_retirement() {
    let (sender, events) = mpsc::sync_channel(1);
    sender.try_send(TrayEvent::Action { generation: 1, action: NativeAction::Quit }).unwrap_or_else(|_| panic!("fixture queue"));
    let failed = Arc::new(AtomicBool::new(true));
    let tray = OrdinaryTray {
        close: Arc::new(AtomicBool::new(false)),
        next: Arc::new(Mutex::new(None)),
        events,
        failed,
        worker: None,
        cleanup_ok: Arc::new(AtomicBool::new(false)),
    };
    assert!(matches!(tray.poll(), Some(TrayEvent::Unavailable)));
    tray.request_close();
    assert!(matches!(tray.poll(), Some(TrayEvent::Unavailable)));
}
#[cfg(test)]
#[test]
fn disconnected_worker_failure_remains_visible_during_retirement() {
    let (sender, events) = mpsc::sync_channel(1);
    drop(sender);
    let tray = OrdinaryTray {
        close: Arc::new(AtomicBool::new(false)),
        next: Arc::new(Mutex::new(None)),
        events,
        failed: Arc::new(AtomicBool::new(false)),
        worker: None,
        cleanup_ok: Arc::new(AtomicBool::new(false)),
    };
    assert!(matches!(tray.poll(), Some(TrayEvent::Unavailable)));
    tray.request_close();
    assert!(matches!(tray.poll(), Some(TrayEvent::Unavailable)));
}
#[cfg(test)]
#[test]
fn saturated_action_queue_latches_unavailable_before_queued_actions() {
    let (sender, events) = mpsc::sync_channel(32);
    let failed = Arc::new(AtomicBool::new(false));
    for _ in 0..32 {
        assert!(deliver_action(&sender, &failed, 1, NativeAction::Quit));
    }
    assert!(!deliver_action(&sender, &failed, 1, NativeAction::Quit));
    let tray = OrdinaryTray {
        close: Arc::new(AtomicBool::new(false)),
        next: Arc::new(Mutex::new(None)),
        events, failed, worker: None,
        cleanup_ok: Arc::new(AtomicBool::new(false)),
    };
    assert!(matches!(tray.poll(), Some(TrayEvent::Unavailable)));
    tray.request_close();
    assert!(matches!(tray.poll(), Some(TrayEvent::Unavailable)));
}

#[cfg(test)]
#[test]
fn close_suppresses_action_enqueued_after_worker_check() {
    // Force the critical interleaving: the worker has passed its close check,
    // but the owner closes before the worker enqueues its action.
    let (sender, events) = mpsc::sync_channel(1);
    let (checked, wait_checked) = mpsc::channel();
    let (release, wait_release) = mpsc::channel();
    let close = Arc::new(AtomicBool::new(false));
    let closing = close.clone();
    let failed = Arc::new(AtomicBool::new(false));
    let worker_failed = failed.clone();
    let worker = thread::spawn(move || {
        assert!(!closing.load(Ordering::Acquire));
        checked.send(()).unwrap();
        wait_release.recv_timeout(Duration::from_secs(1)).unwrap();
        assert!(deliver_action(&sender, &worker_failed, 1, NativeAction::Quit));
    });
    let mut tray = OrdinaryTray { close, next: Arc::new(Mutex::new(None)), events, failed,
        worker: Some(worker), cleanup_ok: Arc::new(AtomicBool::new(true)) };
    wait_checked.recv_timeout(Duration::from_secs(1)).unwrap();
    tray.request_close();
    release.send(()).unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    while !tray.joined() && Instant::now() < until { thread::yield_now(); }
    assert!(tray.joined());
    assert!(tray.poll().is_none());
}

#[cfg(test)]
#[test]
fn panicked_worker_is_joined_with_unconfirmed_cleanup() {
    let (sender, events) = mpsc::sync_channel(1);
    let worker = thread::spawn(move || { drop(sender); panic!("fixture worker panic"); });
    let mut tray = OrdinaryTray { close: Arc::new(AtomicBool::new(false)),
        next: Arc::new(Mutex::new(None)), events, failed: Arc::new(AtomicBool::new(false)),
        worker: Some(worker), cleanup_ok: Arc::new(AtomicBool::new(true)) };
    let until = Instant::now() + Duration::from_secs(2);
    while !tray.joined() && Instant::now() < until { thread::yield_now(); }
    assert!(tray.joined());
    assert!(!tray.cleanup_confirmed());
    assert!(matches!(tray.poll(), Some(TrayEvent::Unavailable)));
}

#[cfg(test)]
#[test]
fn queued_action_keeps_installed_generation_after_new_update() {
    let (sender, events) = mpsc::sync_channel(2);
    let failed = Arc::new(AtomicBool::new(false));
    let tray = OrdinaryTray { close: Arc::new(AtomicBool::new(false)),
        next: Arc::new(Mutex::new(None)), events, failed: failed.clone(),
        worker: None, cleanup_ok: Arc::new(AtomicBool::new(true)) };
    tray.update(1, TrayMenu::default(), true);
    let installed = tray.next.lock().unwrap().take().unwrap();
    assert_eq!(installed.0, 1);
    assert!(deliver_action(&sender, &failed, installed.0, NativeAction::OpenWindow));
    tray.update(2, TrayMenu::default(), true);
    assert!(matches!(tray.poll(), Some(TrayEvent::Action { generation: 1, action: NativeAction::OpenWindow })));
    assert_eq!(tray.next.lock().unwrap().as_ref().unwrap().0, 2);
}

#[cfg(test)]
#[test]
fn close_serializes_with_menu_updates_and_discards_pending_snapshot() {
    use std::sync::Barrier;
    let close = Arc::new(AtomicBool::new(false));
    let next = Arc::new(Mutex::new(None));
    assert!(queue_menu(&close, &next, 1, TrayMenu::default(), true));
    let gate = next.lock().unwrap();
    let start = Arc::new(Barrier::new(3));
    let (c, n, b) = (close.clone(), next.clone(), start.clone());
    let closer = thread::spawn(move || { b.wait(); close_menu(&c, &n); });
    let (c, n, b) = (close.clone(), next.clone(), start.clone());
    let updater = thread::spawn(move || { b.wait(); queue_menu(&c, &n, 2, TrayMenu::default(), true) });
    start.wait();
    drop(gate);
    closer.join().unwrap();
    let _accepted_before_close = updater.join().unwrap();
    assert!(close.load(Ordering::Acquire));
    assert!(next.lock().unwrap().is_none());
    assert!(!queue_menu(&close, &next, 3, TrayMenu::default(), true));
}