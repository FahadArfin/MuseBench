//! Window-owned Shell notifications for portable Windows builds. All copy and click targets
//! are produced from reviewed native run transitions. There is no renderer notification API.
use musebench_core::run_notifications::{NoticeDelivery, NotificationRunId, RunNotice};
use std::{
    collections::{BTreeMap, VecDeque},
    marker::PhantomData,
    rc::Rc,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
};
use windows::{
    core::w,
    Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
};

// Shell text buffers must remain NUL-terminated even when text is truncated.
fn write_shell_text(dest: &mut [u16], text: &str) {
    dest.fill(0);
    let capacity = dest.len().saturating_sub(1);
    let mut used = 0;
    for ch in text.chars() {
        let mut buf = [0; 2];
        let units = ch.encode_utf16(&mut buf);
        if used + units.len() > capacity { break; }
        dest[used..used + units.len()].copy_from_slice(units);
        used += units.len();
    }
}

#[cfg(test)]
#[test]
fn shell_text_is_nul_terminated_when_truncated() {
    let mut dest = [7; 4];
    write_shell_text(&mut dest, "abcd");
    assert_eq!(dest, [97, 98, 99, 0]);
    write_shell_text(&mut dest, "x");
    assert_eq!(dest, [120, 0, 0, 0]);
    write_shell_text(&mut dest, "ab😀");
    assert_eq!(dest, [97, 98, 0, 0]);
    write_shell_text(&mut [], "x");
}

#[path="windows_notification_tone.rs"]
mod tone;
pub use tone::play_tone;

pub enum RunNoticeEvent {
    Receipt(NotificationRunId, NoticeDelivery),
    Open(NotificationRunId),
}
struct Callback {
    attached: AtomicBool,
    message: u32,
    events: Mutex<VecDeque<(u32, u32)>>,
}
unsafe extern "system" fn receive(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    subclass: usize,
    refdata: usize,
) -> LRESULT {
    // SetWindowSubclass receives one Arc-owned reference. Its window-thread
    // owner releases it after successful removal, or WM_NCDESTROY releases
    // it during final window destruction. Failed removal retains the reference.
    let state = unsafe { &*(refdata as *const Callback) };
    if msg == state.message {
        if let (Ok(id), Ok(event)) = (u32::try_from(wp.0), u32::try_from(lp.0)) {
            if matches!(
                event,
                NIN_BALLOONSHOW | NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT | NIN_BALLOONUSERCLICK
            ) {
                if let Ok(mut events) = state.events.try_lock() {
                    if events.len() < 64 {
                        events.push_back((id, event));
                    }
                }
            }
        }
        return LRESULT(0);
    }
    if msg == WM_NCDESTROY {
        let _ = unsafe { RemoveWindowSubclass(hwnd, Some(receive), subclass) };
        state.attached.store(false, Ordering::Release);
        unsafe {
            drop(Arc::from_raw(refdata as *const Callback));
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wp, lp) }
}
pub struct WindowsRunNotifications {
    hwnd: HWND,
    callback: Arc<Callback>,
    retained: BTreeMap<u32, NotificationRunId>,
    custom: BTreeMap<u32, RunNotice>,
    order: VecDeque<u32>,
    _thread: PhantomData<Rc<()>>,
    #[cfg(test)]
    inert: bool,
}
impl WindowsRunNotifications {
    /// Called only from the owning GPUI window thread after a real eligible transition.
    pub fn attach(hwnd: usize) -> Option<Self> {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentThreadId() -> u32;
        }
        let hwnd = HWND(hwnd as *mut _);
        if hwnd.is_invalid()
            || unsafe { GetWindowThreadProcessId(hwnd, None) } != unsafe { GetCurrentThreadId() }
        {
            return None;
        }
        let message = unsafe { RegisterWindowMessageW(w!("MuseBench.Native.RunNotice.v1")) };
        if message == 0 {
            return None;
        }
        let callback = Arc::new(Callback {
            attached: AtomicBool::new(true),
            message,
            events: Mutex::new(VecDeque::new()),
        });
        let raw = Arc::into_raw(callback.clone());
        if !unsafe { SetWindowSubclass(hwnd, Some(receive), raw as usize, raw as usize) }.as_bool()
        {
            unsafe {
                drop(Arc::from_raw(raw));
            }
            return None;
        }
        Some(Self {
            hwnd,
            callback,
            retained: BTreeMap::new(),
            custom: BTreeMap::new(),
            order: VecDeque::new(),
            _thread: PhantomData,
            #[cfg(test)]
            inert: false,
        })
    }
    fn icon(&self, id: u32) -> NOTIFYICONDATAW {
        NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.hwnd,
            uID: id,
            ..Default::default()
        }
    }
    fn remove(&mut self, id: u32) -> Option<NotificationRunId> {
        let row = self.retained.remove(&id)?;
        self.custom.remove(&id);
        self.order.retain(|v| *v != id);
        #[cfg(test)]
        if self.inert {
            return Some(row);
        }
        // Shell_NotifyIconW consumes the stack descriptor synchronously.
        // The local receipt is removed even if Explorer has already lost the icon.
        let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &self.icon(id)) };
        Some(row)
    }
    pub fn submit(
        &mut self,
        target: NotificationRunId,
        notice: RunNotice,
        silent: bool,
    ) -> Result<(), NoticeDelivery> {
        self.submit_with_tone(target, notice, silent, false)
    }
    pub fn submit_with_tone(
        &mut self, target: NotificationRunId, notice: RunNotice, silent: bool, custom: bool,
    ) -> Result<(), NoticeDelivery> {
        if !self.callback.attached.load(Ordering::Acquire) || !crate::ordinary_tray::on_interactive_desktop() {
            return Err(NoticeDelivery::Unsupported);
        }
        let mut random = [0; 4];
        getrandom::fill(&mut random).map_err(|_| NoticeDelivery::Failed)?;
        let id = u32::from_ne_bytes(random);
        if id == 0 || self.retained.contains_key(&id) {
            return Err(NoticeDelivery::Failed);
        }
        let mut data = self.icon(id);
        data.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP | NIF_INFO;
        data.uCallbackMessage = self.callback.message;
        let icon = unsafe {
            SendMessageW(
                self.hwnd,
                WM_GETICON,
                Some(WPARAM(ICON_SMALL as usize)),
                Some(LPARAM(0)),
            )
        };
        data.hIcon = if icon.0 != 0 {
            HICON(icon.0 as *mut _)
        } else {
            unsafe { LoadIconW(None, IDI_APPLICATION) }.map_err(|_| NoticeDelivery::Unsupported)?
        };
        for (dest, text) in [
            (data.szTip.as_mut_slice(), "MuseBench"),
            (data.szInfoTitle.as_mut_slice(), "MuseBench"),
            (data.szInfo.as_mut_slice(), notice.body()),
        ] {
            write_shell_text(dest, text);
        }
        data.dwInfoFlags = NIIF_INFO | NIIF_RESPECT_QUIET_TIME;
        if silent || custom {
            data.dwInfoFlags |= NIIF_NOSOUND;
        }
        if !unsafe { Shell_NotifyIconW(NIM_ADD, &data) }.as_bool() {
            return Err(NoticeDelivery::Unsupported);
        }
        if self.retained.len() >= 5 {
            if let Some(old) = self.order.front().copied() {
                self.remove(old);
            }
        }
        self.retained.insert(id, target);
        if !silent && custom { self.custom.insert(id, notice); }
        self.order.push_back(id);
        Ok(())
    }
    pub fn is_idle(&self) -> bool {
        self.retained.is_empty()
    }

    pub fn poll(&mut self) -> Vec<RunNoticeEvent> {
        self.poll_with_tone(|_| {})
    }
    pub fn poll_with_tone(&mut self, mut on_show: impl FnMut(RunNotice)) -> Vec<RunNoticeEvent> {
        let events = self
            .callback
            .events
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default();
        let mut out = Vec::new();
        for (id, event) in events {
            match event {
                NIN_BALLOONSHOW => {
                    if let Some(target) = self.retained.get(&id) {
                        if let Some(notice) = self.custom.remove(&id) { on_show(notice); }
                        out.push(RunNoticeEvent::Receipt(
                            target.clone(),
                            NoticeDelivery::Shown,
                        ));
                    }
                }
                NIN_BALLOONUSERCLICK => {
                    if let Some(target) = self.remove(id) {
                        out.push(RunNoticeEvent::Open(target));
                    }
                }
                NIN_BALLOONHIDE | NIN_BALLOONTIMEOUT => {
                    self.remove(id);
                }
                _ => {}
            }
        }
        out
    }
}
#[cfg(test)]
pub(crate) fn check_inert_notification_callback(target: NotificationRunId) {
    use windows::core::PCWSTR;
    let hwnd = unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE::default(),
            w!("STATIC"),
            PCWSTR::null(),
            WINDOW_STYLE::default(),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }
    .unwrap();
    let mut owner = WindowsRunNotifications::attach(hwnd.0 as usize).unwrap();
    owner.inert = true;
    let token = 48123;
    owner.retained.insert(token, target.clone());
    owner.order.push_back(token);
    let signal = |id: u32, event: u32| unsafe {
        SendMessageW(
            hwnd,
            owner.callback.message,
            Some(WPARAM(id as usize)),
            Some(LPARAM(event as isize)),
        )
    };
    signal(token + 1, NIN_BALLOONUSERCLICK);
    signal(token, NIN_BALLOONSHOW);
    signal(token, NIN_BALLOONUSERCLICK);
    signal(token, NIN_BALLOONUSERCLICK);
    let events = owner.poll();
    assert!(
        matches!(events.as_slice(),[RunNoticeEvent::Receipt(shown,NoticeDelivery::Shown),RunNoticeEvent::Open(opened)] if shown==&target && opened==&target)
    );
    unsafe { DestroyWindow(hwnd) }.unwrap();
    assert!(!owner.callback.attached.load(Ordering::Acquire));
}

impl Drop for WindowsRunNotifications {
    fn drop(&mut self) {
        while let Some(id) = self.order.front().copied() {
            self.remove(id);
        }
        if self.callback.attached.load(Ordering::Acquire) {
            let raw = Arc::as_ptr(&self.callback);
            if unsafe { RemoveWindowSubclass(self.hwnd, Some(receive), raw as usize) }.as_bool() {
                self.callback.attached.store(false, Ordering::Release);
                unsafe {
                    drop(Arc::from_raw(raw));
                }
            }
        }
    }
}
