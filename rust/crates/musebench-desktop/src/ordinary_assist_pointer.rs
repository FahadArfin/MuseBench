//! A coordinate is usable only in the client pixels reviewed by the caller.
//! Never dispatch to the desktop input queue. A native, bounded child window
//! and its accessibility provider must independently agree about the target.
use super::{catalog::WindowIdentity, inspect, Action, Read, EXPIRED, STOPPED};
use std::{
    cell::Cell,
    mem::size_of,
    sync::{atomic::{AtomicBool, Ordering}, mpsc, Arc},
    time::{Duration, Instant},
};
use windows::{
    core::{BOOL, Interface},
    Win32::{
        Foundation::{HWND, LPARAM, POINT, RECT, WPARAM},
        Graphics::Gdi::{ClientToScreen, MonitorFromPoint, MONITOR_DEFAULTTONULL},
        System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED},
        UI::{
            Accessibility::*,
            HiDpi::{SetThreadDpiAwarenessContext, GetDpiForWindow, DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
            Input::KeyboardAndMouse::{GetAsyncKeyState, IsWindowEnabled},
            WindowsAndMessaging::*,
        },
    },
};

const DENIED: &str = "This point is not on a supported, unobstructed Windows control.";
const UNCERTAIN: &str = "The pointer request may have been delivered. Check the app and do not retry.";
static CHECKING: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind { Click, Wheel(i32, i32), Drag }

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control { Button, List, Tree, Track }

#[derive(Clone, PartialEq)]
struct Surface {
    hwnd: isize,
    thread: u32,
    class: String,
    atom: u16,
    style: u32,
    rect: RECT,
    client: RECT,
    dpi: u32,
}

#[derive(Clone)]
struct Route {
    root: Surface,
    child: Surface,
    pid: u32,
    control: Control,
    kind: Kind,
    points: Vec<POINT>,
    cursor: POINT,
}

fn handle(raw: isize) -> HWND { HWND(raw as *mut _) }

fn contains(r: RECT, point: POINT) -> bool {
    point.x >= r.left && point.x < r.right && point.y >= r.top && point.y < r.bottom
}

fn restricted(s: &str) -> bool {
    if inspect::sensitive(s) || s.encode_utf16().count() > 200
        || s.chars().any(|c| c.is_control() || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}'
            | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}'))
    {
        return true;
    }
    let key: String = s.chars().filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase()).collect();
    ["security", "administra", "elevat", "consent", "signin", "login", "passkey", "unlock",
        "authentication", "authorization", "permission", "privilege", "approval", "verifyidentity",
        "windowshello", "account", "profile", "antivirus", "firewall", "certificate", "protected",
        "payment", "checkout", "recoverykey", "authcode", "token", "credential", "twofactor",
        "webauthn", "dialog", "credui", "defender", "securedesktop", "uacprompt", "smartscreen",
        "commandprompt", "console", "powershell", "cascadia", "mintty", "putty", "shell",
        "chatgpt", "musebench", "codex", "devtools", "remotedesktop", "webview", "chrome",
        "bitwarden", "lastpass", "keepass", "1password", "vault", "passphrase", "resetpassword"]
        .iter().any(|term| key.contains(*term))
        || s.split(|c: char| !c.is_alphanumeric()).any(|word| matches!(word.to_ascii_lowercase().as_str(),
            "yes" | "ok" | "approve" | "allow" | "grant" | "accept" | "trust" | "verify"
            | "confirm" | "authenticate" | "authorize" | "install" | "run" | "launch"
            | "execute" | "purchase" | "pay" | "transfer" | "submit"))
}

fn class_name(hwnd: HWND) -> Read<String> {
    let mut buf = [0u16; 256];
    let count = unsafe { GetClassNameW(hwnd, &mut buf) };
    if !(1..255).contains(&count) { return Err(DENIED); }
    let class = String::from_utf16(&buf[..count as usize]).map_err(|_| DENIED)?;
    if class.starts_with('#') || restricted(&class) { return Err(DENIED); }
    Ok(class)
}

fn owner(hwnd: HWND, root: HWND, pid: u32) -> Read<u32> {
    let mut actual = 0;
    let thread = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut actual)) };
    if thread == 0 || actual != pid || pid == 0 || pid == std::process::id()
        || unsafe { GetAncestor(hwnd, GA_ROOT) } != root
        || hwnd != root && !unsafe { IsChild(root, hwnd) }.as_bool()
    {
        return Err(EXPIRED);
    }
    Ok(thread)
}

impl Surface {
    fn read(hwnd: HWND, window: &WindowIdentity) -> Read<Self> {
        let root = handle(window.hwnd);
        let thread = owner(hwnd, root, window.pid)?;
        let mut info = WINDOWINFO { cbSize: size_of::<WINDOWINFO>() as u32, ..Default::default() };
        let mut origin = POINT::default();
        let mut local = RECT::default();
        let dpi = unsafe { GetDpiForWindow(hwnd) };
        unsafe {
            GetWindowInfo(hwnd, &mut info).map_err(|_| EXPIRED)?;
            GetClientRect(hwnd, &mut local).map_err(|_| EXPIRED)?;
            if dpi == 0 || !ClientToScreen(hwnd, &mut origin).as_bool()
                || !IsWindowVisible(hwnd).as_bool() || !IsWindowEnabled(hwnd).as_bool()
                || info.dwStyle.0 & WS_DISABLED.0 != 0
                || (info.dwStyle.0 & WS_CHILD.0 != 0) != (hwnd != root)
                || info.dwExStyle.0 & (WS_EX_LAYOUTRTL.0 | WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0
                    | WS_EX_NOACTIVATE.0 | WS_EX_TOOLWINDOW.0) != 0
            {
                return Err(DENIED);
            }
        }
        let client = info.rcClient;
        if local.left != 0 || local.top != 0 || local.right <= 0 || local.bottom <= 0
            || origin.x != client.left || origin.y != client.top
            || client.left.checked_add(local.right) != Some(client.right)
            || client.top.checked_add(local.bottom) != Some(client.bottom)
            || client.left < info.rcWindow.left || client.top < info.rcWindow.top
            || client.right > info.rcWindow.right || client.bottom > info.rcWindow.bottom
        {
            return Err(DENIED);
        }
        Ok(Self { hwnd: hwnd.0 as isize, class: class_name(hwnd)?, thread, dpi,
            style: info.dwStyle.0, rect: info.rcWindow, client, atom: info.atomWindowType })
    }
}

fn route(
    window: &WindowIdentity, action: &Action, dimensions: (u32, u32),
) -> Read<Route> {
    let root = Surface::read(handle(window.hwnd), window)?;
    let (width, height) = dimensions;
    if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) || width * height > 16_000_000
        || root.client.left.checked_add(width as i32) != Some(root.client.right)
        || root.client.top.checked_add(height as i32) != Some(root.client.bottom)
        || root.rect.left != window.x || root.rect.top != window.y
        || window.x.checked_add(window.width) != Some(root.rect.right)
        || window.y.checked_add(window.height) != Some(root.rect.bottom)
    { return Err(EXPIRED); }
    let point = |x: f64, y: f64| -> Read<POINT> {
        if !(0.0..=1.0).contains(&x) || !(0.0..=1.0).contains(&y) { return Err(DENIED); }
        Ok(POINT {
            x: root.client.left + (x * f64::from(width - 1)).round() as i32,
            y: root.client.top + (y * f64::from(height - 1)).round() as i32,
        })
    };
    let (kind, start, end) = match *action {
        Action::Point { x, y, .. } => (Kind::Click, point(x, y)?, None),
        Action::Scroll { x, y, delta_x, delta_y, .. } if (-1200..=1200).contains(&delta_x)
            && (-1200..=1200).contains(&delta_y) && (delta_x != 0 || delta_y != 0) => {
            let wheel = |d: i32| d.signum() * ((d.abs() + 119) / 120) * 120;
            (Kind::Wheel(wheel(delta_x), -wheel(delta_y)), point(x, y)?, None)
        }
        Action::Drag { x, y, to_x, to_y, .. } =>
            (Kind::Drag, point(x, y)?, Some(point(to_x, to_y)?)),
        _ => return Err(DENIED),
    };
    let child = Surface::read(unsafe { WindowFromPoint(start) }, window)?;
    if child.hwnd == root.hwnd || child.thread != root.thread || child.dpi != root.dpi
        || !contains(child.client, start)
    { return Err(DENIED); }
    // Limit delivery to native control classes with a known client message
    // contract. No editor, web surface, popup, owner-drawn button or shell.
    let control = match (child.class.to_ascii_lowercase().as_str(), kind) {
        ("button", Kind::Click) if matches!(child.style & 0xf, 0..=6 | 9) => Control::Button,
        ("listbox" | "syslistview32", Kind::Click | Kind::Wheel(..)) => Control::List,
        ("systreeview32", Kind::Click | Kind::Wheel(..)) => Control::Tree,
        ("msctls_trackbar32", Kind::Drag) => Control::Track,
        _ => return Err(DENIED),
    };
    let mut points = vec![start];
    if let Some(end) = end {
        let vertical = child.style & 2 != 0; // TBS_VERT
        if start == end || !contains(child.client, end)
            || vertical && start.x != end.x || !vertical && start.y != end.y
        { return Err(DENIED); }
        for i in 1..=16 {
            let next = POINT { x: start.x + (end.x - start.x) * i / 16,
                y: start.y + (end.y - start.y) * i / 16 };
            if points.last() != Some(&next) { points.push(next); }
        }
    }
    let mut cursor = POINT::default();
    unsafe { GetCursorPos(&mut cursor) }.map_err(|_| DENIED)?;
    Ok(Route { root, child, control, kind, points, pid: window.pid, cursor })
}

// WindowFromPoint alone can skip transparent or disabled overlays. Check the
// z-order above the root and reject every unrelated child over the path.
struct Scan {
    root: HWND,
    child: HWND,
    pid: u32,
    area: RECT,
    count: usize,
    found: bool,
    clear: bool,
}

unsafe extern "system" fn scan(hwnd: HWND, data: LPARAM) -> BOOL {
    // SAFETY: both enumerations are synchronous. No callback retains scan.
    let s = unsafe { &mut *(data.0 as *mut Scan) };
    s.count += 1;
    if s.count > 4096 { s.clear = false; return BOOL(0); }
    if hwnd == s.root { s.found = true; return BOOL(1); }
    let nested = unsafe { IsChild(s.root, hwnd) }.as_bool();
    if !nested && s.found || !unsafe { IsWindowVisible(hwnd) }.as_bool() { return BOOL(1); }
    if nested {
        let mut pid = 0;
        if unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) } == 0 || pid != s.pid {
            s.clear = false;
            return BOOL(0);
        }
        if hwnd == s.child || unsafe { IsChild(hwnd, s.child) }.as_bool() { return BOOL(1); }
    }
    let mut r = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut r) }.is_err()
        || r.left < s.area.right && r.right > s.area.left && r.top < s.area.bottom && r.bottom > s.area.top
    {
        s.clear = false;
        return BOOL(0);
    }
    BOOL(1)
}

thread_local! {
    static FOCUS: Cell<(isize, bool)> = const { Cell::new((0, false)) };
}
unsafe extern "system" fn changed(
    _: HWINEVENTHOOK, _: u32, hwnd: HWND, _: i32, _: i32, _: u32, _: u32,
) {
    let _ = FOCUS.try_with(|state| {
        let (root, intact) = state.get();
        state.set((root, intact && hwnd.0 as isize == root));
    });
}

struct Foreground(HWINEVENTHOOK);
impl Drop for Foreground {
    fn drop(&mut self) {
        unsafe { let _ = UnhookWinEvent(self.0); }
        let _ = FOCUS.try_with(|state| state.set((0, false)));
    }
}
fn focused(root: isize) -> bool {
    unsafe {
        let _ = PeekMessageW(&mut MSG::default(), None, 0, 0, PM_NOREMOVE);
        GetForegroundWindow() == handle(root) && FOCUS.with(|state| state.get() == (root, true))
    }
}

// Clear the thread-local observation even when hook installation fails.
struct FocusState;
impl Drop for FocusState {
    fn drop(&mut self) { let _ = FOCUS.try_with(|state| state.set((0, false))); }
}

struct Pixels(DPI_AWARENESS_CONTEXT);
impl Pixels {
    fn enter() -> Read<Self> {
        let old = unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        if old.0.is_null() { return Err(DENIED); }
        Ok(Self(old))
    }
}
impl Drop for Pixels {
    fn drop(&mut self) { unsafe { let _ = SetThreadDpiAwarenessContext(self.0); } }
}

impl Route {
    fn unobstructed(&self) -> Read<()> {
        let a = self.points[0];
        let b = *self.points.last().ok_or(DENIED)?;
        let area = RECT { left: a.x.min(b.x), top: a.y.min(b.y),
            right: a.x.max(b.x) + 1, bottom: a.y.max(b.y) + 1 };
        let root = handle(self.root.hwnd);
        let child = handle(self.child.hwnd);
        let mut s = Scan { root, child, pid: self.pid, area, count: 0, found: false, clear: true };
        let data = LPARAM((&mut s as *mut Scan) as isize);
        unsafe {
            EnumWindows(Some(scan), data).map_err(|_| DENIED)?;
            if !s.found || !s.clear || !EnumChildWindows(Some(root), Some(scan), data).as_bool()
                || !s.clear
            { return Err(DENIED); }
            // The only supported drag follows a trackbar axis. This visits
            // every physical pixel, including between the 16 move messages.
            for y in area.top..area.bottom {
                for x in area.left..area.right {
                    let p = POINT { x, y };
                    if MonitorFromPoint(p, MONITOR_DEFAULTTONULL).0.is_null() || WindowFromPoint(p) != child {
                        return Err(DENIED);
                    }
                }
            }
        }
        Ok(())
    }

    fn quiet(&self, pressed: bool) -> Read<()> {
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        let root = handle(self.root.hwnd);
        let child = handle(self.child.hwnd);
        let mut cursor = POINT::default();
        unsafe {
            GetGUIThreadInfo(self.root.thread, &mut info).map_err(|_| DENIED)?;
            GetCursorPos(&mut cursor).map_err(|_| DENIED)?;
            if cursor != self.cursor || info.hwndActive != root || info.hwndFocus.is_invalid()
                || !info.hwndMenuOwner.0.is_null() || !info.hwndMoveSize.0.is_null()
                || (info.flags & (GUI_INMENUMODE | GUI_INMOVESIZE | GUI_POPUPMENUMODE | GUI_SYSTEMMENUMODE)).0 != 0
                || pressed && info.hwndCapture != child || !pressed && !info.hwndCapture.0.is_null()
                || owner(info.hwndFocus, root, self.pid)? != self.root.thread
                || (1..=254).any(|vk| GetAsyncKeyState(vk) < 0)
            { return Err(DENIED); }
        }
        if info.hwndFocus != root && info.hwndFocus != child {
            let class = class_name(info.hwndFocus)?.to_ascii_lowercase();
            if !matches!(class.as_str(), "button" | "listbox" | "syslistview32" | "systreeview32" | "msctls_trackbar32") {
                return Err(DENIED);
            }
        }
        Ok(())
    }

    fn confirm(&self, window: &WindowIdentity, active: &dyn Fn() -> bool, pressed: bool) -> Read<()> {
        if !active() || !focused(window.hwnd) { return Err(STOPPED); }
        // current_if also checks the pinned process image and start time,
        // Windows user, token, interactive input desktop and original caption.
        if !window.current_if(active) || Surface::read(handle(self.root.hwnd), window)? != self.root
            || Surface::read(handle(self.child.hwnd), window)? != self.child
        { return Err(EXPIRED); }
        self.unobstructed()?;
        self.quiet(pressed)?;
        if !active() || !focused(window.hwnd) { return Err(STOPPED); }
        Ok(())
    }
}

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) { unsafe { CoUninitialize() } }
}

fn public_text(value: windows::core::BSTR) -> Read<String> {
    if value.len() > 200 { return Err(DENIED); }
    let text = String::from_utf16(&value).map_err(|_| DENIED)?;
    if restricted(&text) { return Err(DENIED); }
    Ok(text)
}

// Only this read-only worker calls accessibility providers. It never owns
// the authorization closure or any ability to deliver a pointer message.
#[allow(non_upper_case_globals)]
unsafe fn accessibility(route: &Route, title: &str, live: &dyn Fn() -> bool) -> Read<()> {
    let _dpi = Pixels::enter()?;
    CoInitializeEx(None, COINIT_MULTITHREADED).ok().map_err(|_| DENIED)?;
    let _apartment = Apartment;
    let api: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
        .map_err(|_| DENIED)?;
    let bounded = api.cast::<IUIAutomation2>().map_err(|_| DENIED)?;
    bounded.SetConnectionTimeout(200).map_err(|_| DENIED)?;
    bounded.SetTransactionTimeout(200).map_err(|_| DENIED)?;
    let root = api.ElementFromHandle(handle(route.root.hwnd)).map_err(|_| DENIED)?;
    let child = api.ElementFromHandle(handle(route.child.hwnd)).map_err(|_| DENIED)?;
    let raw = api.RawViewWalker().map_err(|_| DENIED)?;
    let view = api.ControlViewWalker().map_err(|_| DENIED)?;
    let same = |a: &IUIAutomationElement, b: &IUIAutomationElement| {
        api.CompareElements(a, b).is_ok_and(|same| same.as_bool())
    };
    if !live() || !root.GetCurrentPatternAs::<IUIAutomationWindowPattern>(UIA_WindowPatternId)
        .and_then(|pattern| pattern.CurrentIsModal()).is_ok_and(|modal| !modal.as_bool())
    { return Err(DENIED); }
    if let Kind::Wheel(x, y) = route.kind {
        let scroll = child.GetCurrentPatternAs::<IUIAutomationScrollPattern>(UIA_ScrollPatternId)
            .map_err(|_| DENIED)?;
        if x != 0 && !scroll.CurrentHorizontallyScrollable().is_ok_and(|v| v.as_bool())
            || y != 0 && !scroll.CurrentVerticallyScrollable().is_ok_and(|v| v.as_bool())
        { return Err(DENIED); }
    }
    let mut original = Vec::new();
    // All delivered drag positions must be on a single slider. Repeat the
    // initial hit after walking the path to catch a replaced virtual child.
    for (i, &point) in route.points.iter().chain(route.points.first()).enumerate() {
        if !live() || WindowFromPoint(point) != handle(route.child.hwnd) { return Err(EXPIRED); }
        let mut el = api.ElementFromPoint(point).map_err(|_| DENIED)?;
        let mut reached_child = false;
        let mut reached_root = false;
        for level in 0..=16 {
            if !live() || el.CurrentProcessId().ok().and_then(|v| u32::try_from(v).ok()) != Some(route.pid)
                || el.CurrentIsPassword().map_err(|_| DENIED)?.as_bool()
                || el.CurrentIsOffscreen().map_err(|_| DENIED)?.as_bool()
                || !el.CurrentIsEnabled().map_err(|_| DENIED)?.as_bool()
                || !el.CurrentIsControlElement().map_err(|_| DENIED)?.as_bool()
                || el.cast::<IUIAutomationElement9>().and_then(|v| v.CurrentIsDialog())
                    .map_err(|_| DENIED)?.as_bool()
                || !contains(el.CurrentBoundingRectangle().map_err(|_| DENIED)?, point)
            { return Err(DENIED); }
            let hwnd = el.CurrentNativeWindowHandle().map_err(|_| DENIED)?;
            let ty = el.CurrentControlType().map_err(|_| DENIED)?;
            let at_root = same(&el, &root);
            let at_child = same(&el, &child);
            if at_root {
                if !reached_child || hwnd != handle(route.root.hwnd) || ty != UIA_WindowControlTypeId {
                    return Err(DENIED);
                }
            } else if at_child {
                let allowed = match route.control {
                    Control::Button => level == 0 && matches!(ty, UIA_ButtonControlTypeId
                        | UIA_CheckBoxControlTypeId | UIA_RadioButtonControlTypeId),
                    Control::List => ty == UIA_ListControlTypeId && (level > 0 || route.kind != Kind::Click),
                    Control::Tree => ty == UIA_TreeControlTypeId && (level > 0 || route.kind != Kind::Click),
                    Control::Track => ty == UIA_SliderControlTypeId && (level > 0 || point != route.points[0]),
                };
                if !allowed || reached_child || hwnd != handle(route.child.hwnd) { return Err(DENIED); }
                reached_child = true;
            } else if reached_child {
                if !matches!(ty, UIA_GroupControlTypeId | UIA_PaneControlTypeId)
                    || !hwnd.0.is_null() && (owner(hwnd, handle(route.root.hwnd), route.pid)? != route.root.thread
                        || !IsChild(hwnd, handle(route.child.hwnd)).as_bool())
                { return Err(DENIED); }
            } else {
                let allowed = match route.control {
                    Control::List => ty == UIA_ListItemControlTypeId,
                    Control::Tree => ty == UIA_TreeItemControlTypeId,
                    Control::Track => ty == UIA_ThumbControlTypeId
                        || point != route.points[0] && ty == UIA_ButtonControlTypeId,
                    Control::Button => false,
                };
                if !allowed || !hwnd.0.is_null() && hwnd != handle(route.child.hwnd) { return Err(DENIED); }
            }
            // Never request Value, Text or help content, even on an eligible
            // control. Reject a password transition before reading the name.
            if !live() { return Err(STOPPED); }
            let id = public_text(el.CurrentAutomationId().map_err(|_| DENIED)?)?;
            let class = public_text(el.CurrentClassName().map_err(|_| DENIED)?)?;
            if !live() || el.CurrentIsPassword().map_err(|_| DENIED)?.as_bool() { return Err(DENIED); }
            let name = public_text(el.CurrentName().map_err(|_| DENIED)?)?;
            if level == 0 && route.kind == Kind::Click && name.trim().is_empty() { return Err(DENIED); }
            if i == 0 || i == route.points.len() {
                let bounds = el.CurrentBoundingRectangle().map_err(|_| DENIED)?;
                let evidence = (hwnd, ty, id, class, name.clone(), bounds);
                if i == 0 {
                    original.push((el.clone(), evidence));
                } else {
                    let (expected, before) = original.get(level).ok_or(EXPIRED)?;
                    if before != &evidence || !same(expected, &el)
                        || at_root && original.len() != level + 1
                    { return Err(EXPIRED); }
                }
            }
            if at_root {
                if name != title { return Err(DENIED); }
                reached_root = true;
                break;
            }
            let parent = raw.GetParentElement(&el).map_err(|_| DENIED)?;
            if !same(&parent, &view.GetParentElement(&el).map_err(|_| DENIED)?) { return Err(DENIED); }
            el = parent;
        }
        if !reached_root || !live() { return Err(DENIED); }
    }
    Ok(())
}

struct Slot;
impl Drop for Slot {
    fn drop(&mut self) { CHECKING.store(false, Ordering::Release); }
}
struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) { self.0.store(true, Ordering::Release); }
}

fn check_accessibility(route: &Route, window: &WindowIdentity, active: &dyn Fn() -> bool) -> Read<()> {
    let deadline = Instant::now() + Duration::from_millis(2300);
    let cancel = Cancel(Arc::new(AtomicBool::new(false)));
    let revoked = cancel.0.clone();
    let (send, receive) = mpsc::sync_channel(1);
    let reviewed = route.clone();
    let target = window.clone();
    CHECKING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire).map_err(|_| DENIED)?;
    let slot = Slot;
    std::thread::Builder::new().name("MuseBench pointer hit review".into()).spawn(move || {
        // Keep admission until a slow provider returns, even after Stop.
        let _slot = slot;
        let live = || !revoked.load(Ordering::Acquire) && Instant::now() < deadline
            && unsafe { GetForegroundWindow() } == handle(target.hwnd);
        let result = if target.current_if(&live) && live() {
            unsafe { accessibility(&reviewed, &target.title, &live) }
        } else { Err(EXPIRED) };
        if live() { let _ = send.try_send(result); }
    }).map_err(|_| DENIED)?;
    loop {
        if !active() || !focused(window.hwnd) || Instant::now() >= deadline { return Err(STOPPED); }
        route.quiet(false)?;
        match receive.recv_timeout(Duration::from_millis(10)) {
            Ok(result) if Instant::now() < deadline => return result,
            Err(mpsc::RecvTimeoutError::Timeout) => (),
            _ => return Err(DENIED),
        }
    }
}

fn packed(x: i32, y: i32) -> Read<LPARAM> {
    let x = i16::try_from(x).map_err(|_| DENIED)? as u16;
    let y = i16::try_from(y).map_err(|_| DENIED)? as u16;
    Ok(LPARAM((u32::from(x) | (u32::from(y) << 16)) as i32 as isize))
}

impl Route {
    fn local(&self, p: POINT) -> Read<LPARAM> {
        if !contains(self.child.client, p) { return Err(DENIED); }
        packed(p.x.checked_sub(self.child.client.left).ok_or(DENIED)?,
            p.y.checked_sub(self.child.client.top).ok_or(DENIED)?)
    }

    // No replay, queue attachment, cursor movement or process-global button
    // state. A successful synchronous return establishes delivery only.
    fn send(&self, message: u32, keys: usize, location: LPARAM) -> Read<()> {
        let child = handle(self.child.hwnd);
        if owner(child, handle(self.root.hwnd), self.pid)? != self.child.thread
            || class_name(child)? != self.child.class
        { return Err(EXPIRED); }
        let mut result = usize::MAX;
        let accepted = unsafe {
            SendMessageTimeoutW(child, message, WPARAM(keys), location,
                SMTO_BLOCK | SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT, 125, Some(&mut result))
        };
        if accepted.0 == 0 || result != 0 { return Err(UNCERTAIN); }
        Ok(())
    }

    fn deliver(&self, window: &WindowIdentity, active: &dyn Fn() -> bool) -> Read<()> {
        let start = self.points[0];
        if let Kind::Wheel(x, y) = self.kind {
            let screen = packed(start.x, start.y)?;
            for (message, delta) in [(WM_MOUSEWHEEL, y), (WM_MOUSEHWHEEL, x)] {
                if delta == 0 { continue; }
                self.confirm(window, active, false)?;
                self.send(message, (delta as i16 as u16 as usize) << 16, screen)?;
            }
        } else {
            let points: Vec<_> = self.points.iter().map(|p| self.local(*p)).collect::<Read<_>>()?;
            self.confirm(window, active, false)?;
            // Arm before the first message. A timeout may mean that the app
            // received the press but did not finish handling it.
            let mut press = Press { route: self, armed: true };
            self.send(WM_LBUTTONDOWN, 1, points[0])?;
            for &location in &points[1..] {
                self.confirm(window, active, true)?;
                self.send(WM_MOUSEMOVE, 1, location)?;
            }
            self.confirm(window, active, true)?;
            self.send(WM_LBUTTONUP, 0, *points.last().ok_or(UNCERTAIN)?)?;
            self.quiet(false)?;
            press.armed = false;
        }
        self.confirm(window, active, false)
    }
}

fn may_cancel_capture(query_succeeded: bool, capture: isize, child: isize) -> bool {
    query_succeeded && (capture == 0 || capture == child)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn pointer_cancel_requires_known_compatible_capture() {
    assert!(!may_cancel_capture(false, 0, 42));
    assert!(!may_cancel_capture(false, 42, 42));
    assert!(!may_cancel_capture(true, 99, 42));
    assert!(may_cancel_capture(true, 0, 42));
    assert!(may_cancel_capture(true, 42, 42));
}

struct Press<'a> { route: &'a Route, armed: bool }
impl Drop for Press<'_> {
    fn drop(&mut self) {
        if !self.armed { return; }
        // A button-up can activate the button after Stop. Cancel the native
        // control's capture instead, only at the original HWND/PID/thread.
        // There is never a synthetic, system-wide held mouse button.
        let mut info = GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, ..Default::default() };
        // A timed-out handler may still be acquiring capture. Never
        // redirect cleanup to whichever window currently has focus.
        // SAFETY: info has the required size and is writable for the duration
        // of this synchronous query. Failure leaves capture ownership unknown.
        let known = unsafe { GetGUIThreadInfo(self.route.child.thread, &mut info) }.is_ok();
        if !may_cancel_capture(known, info.hwndCapture.0 as isize, self.route.child.hwnd) { return; }
        let _ = self.route.send(WM_CANCELMODE, 0, LPARAM(0));
    }
}

static DISPATCHING: AtomicBool = AtomicBool::new(false);
struct Dispatch;
impl Drop for Dispatch {
    fn drop(&mut self) { DISPATCHING.store(false, Ordering::Release); }
}

pub(super) fn dispatch(
    target: &WindowIdentity, action: &Action, active: impl Fn() -> bool, dimensions: (u32, u32),
) -> Read<()> {
    DISPATCHING.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| STOPPED)?;
    let _dispatch = Dispatch;
    if !active() || restricted(&target.title) || target.title.is_empty()
        || unsafe { GetForegroundWindow() } != handle(target.hwnd)
    { return Err(EXPIRED); }
    let _dpi = Pixels::enter()?;
    FOCUS.with(|state| state.set((target.hwnd, true)));
    let _focus_state = FocusState;
    let hook = unsafe { SetWinEventHook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND,
        None, Some(changed), 0, 0, WINEVENT_OUTOFCONTEXT) };
    if hook.0.is_null() { return Err(DENIED); }
    let _focus = Foreground(hook);
    if !focused(target.hwnd) || !target.current_if(&active) || !active() { return Err(EXPIRED); }
    let route = route(target, action, dimensions)?;
    route.confirm(target, &active, false)?;
    check_accessibility(&route, target, &active)?;
    route.confirm(target, &active, false)?;
    // From this point a failure, including a Stop or a lost recipient,
    // is an unknown outcome. A new observation is required in every case.
    route.deliver(target, &active).map_err(|_| UNCERTAIN)
}
