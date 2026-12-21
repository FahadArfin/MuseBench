// No launch, input, activation, accessibility traversal or title query takes
// place during discovery. Only a separate approval can spend a launch permit.
mod session { include!("ordinary_assist_catalog/session.rs"); }
mod policy { include!("ordinary_assist_catalog/policy.rs"); }
mod image { include!("ordinary_assist_catalog/image.rs"); }
mod install { include!("ordinary_assist_catalog/install.rs"); }
mod signature { include!("ordinary_assist_catalog/signature.rs"); }
mod registered { include!("ordinary_assist_catalog/registered.rs"); }
mod launch { include!("ordinary_assist_catalog/launch.rs"); }

use self::image::{Image, Process};
use self::session::Owner;
use std::{collections::BTreeMap, sync::Arc};
use windows::{
    core::BOOL,
    Win32::{
        Foundation::{HWND, LPARAM, RECT},
        Graphics::Gdi::{MonitorFromWindow, MONITOR_DEFAULTTONULL},
        UI::{
            Input::KeyboardAndMouse::IsWindowEnabled,
            WindowsAndMessaging::{
                EnumWindows, GA_ROOT, GA_ROOTOWNER, GWL_EXSTYLE, GetAncestor, GetClassNameW,
                GetShellWindow, GetWindowDisplayAffinity, GetWindowLongW, GetWindowRect,
                GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindow, IsWindowVisible,
                WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
            },
        },
    },
};

const SESSION: &str = "Desktop Assist needs an unlocked, non-administrator Windows session.";
const CANCELLED: &str = "Desktop Assist access changed. Review the app again.";
const STALE: &str = "The app or its windows changed. Refresh the app list.";
const UNAVAILABLE: &str = "Windows could not provide a compatible list of visible windows.";

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmGetWindowAttribute(handle: isize, attribute: u32, value: *mut u32, size: u32) -> i32;
}

#[derive(Clone)]
pub(super) struct AppIdentity {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) path: String,
    image: Arc<Image>,
    owner: Owner,
    processes: Vec<Arc<Process>>,
    registration: Option<Arc<registered::Registration>>,
}

impl AppIdentity {
    fn bound(&self) -> bool {
        self.id == self.image.id && self.name == self.image.name && self.path == self.image.path
    }

    pub(super) fn current(&self) -> bool {
        if !self.bound() || !self.owner.current() { return false; }
        match &self.registration {
            Some(entry) => self.processes.is_empty() && entry.available() && entry.current(&self.image),
            None => self.processes.iter().any(|process|
                Arc::ptr_eq(&process.image, &self.image) && process.current(&self.owner)),
        }
    }

    pub(super) fn launchable(&self) -> bool {
        self.bound() && self.processes.is_empty()
            && self.registration.as_ref().is_some_and(|entry| entry.available())
    }

    pub(super) fn launch(&self, current: &dyn Fn() -> bool) -> Result<u32, &'static str> {
        let entry = self.registration.as_ref().ok_or(STALE)?;
        if !self.bound() || !self.processes.is_empty() { return Err(STALE); }
        launch::once(entry, &self.image, &self.owner, current)
    }
}

#[derive(Clone, PartialEq, Eq)]
struct Frame {
    hwnd: isize,
    pid: u32,
    thread: u32,
    class: String,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

fn frame(hwnd: isize) -> Option<Frame> {
    let h = HWND(hwnd as *mut _);
    let mut pid = 0;
    let mut rect = RECT::default();
    let mut affinity = u32::MAX;
    let mut cloaked = u32::MAX;
    let mut name = [0u16; 256];
    // All HWND queries here concern top-level visibility, ownership, class
    // and geometry only. The shell and system-owned dialogs are ineligible.
    let (thread, count) = unsafe {
        let thread = GetWindowThreadProcessId(h, Some(&mut pid));
        if thread == 0 || pid == 0 || pid == std::process::id()
            || !IsWindow(Some(h)).as_bool() || !IsWindowVisible(h).as_bool()
            || !IsWindowEnabled(h).as_bool() || IsIconic(h).as_bool() || h == GetShellWindow()
            || GetAncestor(h, GA_ROOT) != h || GetAncestor(h, GA_ROOTOWNER) != h
            || GetWindowLongW(h, GWL_EXSTYLE) as u32 & (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) != 0
            || MonitorFromWindow(h, MONITOR_DEFAULTTONULL).0.is_null()
            || !session::default_desktop(thread)
            || DwmGetWindowAttribute(hwnd, 14, &mut cloaked, 4) != 0 || cloaked != 0
            || GetWindowDisplayAffinity(h, &mut affinity).is_err() || affinity != 0
        {
            return None;
        }
        GetWindowRect(h, &mut rect).ok()?;
        (thread, GetClassNameW(h, &mut name))
    };
    if count <= 0 || count as usize >= name.len() - 1 { return None; }
    let class = String::from_utf16(&name[..count as usize]).ok()?;
    let width = rect.right.checked_sub(rect.left)?;
    let height = rect.bottom.checked_sub(rect.top)?;
    if !policy::class_allowed(&class) || width <= 0 || height <= 0 { return None; }
    Some(Frame { hwnd, pid, thread, class, x: rect.left, y: rect.top, width, height })
}

fn handles() -> Result<Vec<isize>, &'static str> {
    const LIMIT: usize = 4096;
    unsafe extern "system" fn collect(hwnd: HWND, data: LPARAM) -> BOOL {
        // EnumWindows is synchronous. Only append to the caller's preallocated
        // list here, never invoke Rust callbacks or open processes in the ABI.
        let out = unsafe { &mut *(data.0 as *mut Vec<isize>) };
        if out.len() >= LIMIT { return BOOL(0); }
        out.push(hwnd.0 as isize);
        BOOL(1)
    }
    let mut out = Vec::<isize>::with_capacity(LIMIT);
    unsafe { EnumWindows(Some(collect), LPARAM((&mut out as *mut Vec<isize>) as isize)) }
        .map_err(|_| UNAVAILABLE)?;
    Ok(out)
}

pub(super) fn apps(
    current: &dyn Fn() -> bool, include_registered: bool,
) -> Result<Vec<AppIdentity>, &'static str> {
    if !current() { return Err(CANCELLED); }
    let owner = Owner::local().ok_or(SESSION)?;
    let mut processes = BTreeMap::<u32, Option<Arc<Process>>>::new();
    let mut images = Vec::new();
    let mut observed = Vec::new();
    for hwnd in handles()? {
        if !current() { return Err(CANCELLED); }
        let Some(view) = frame(hwnd) else { continue };
        let process = processes.entry(view.pid).or_insert_with(|| {
            Process::open(view.pid, &owner, &images, current).map(Arc::new)
        });
        let Some(process) = process else { continue };
        if frame(hwnd).as_ref() != Some(&view) { continue; }
        if !images.iter().any(|image| Arc::ptr_eq(image, &process.image)) {
            images.push(Arc::clone(&process.image));
        }
        observed.push((hwnd, Arc::clone(process)));
        if images.len() == 200 { break; }
    }
    if !owner.current() { return Err(SESSION); }
    let mut result = Vec::new();
    for image in images {
        if !current() { return Err(CANCELLED); }
        let mut instances: Vec<Arc<Process>> = Vec::new();
        for (hwnd, process) in &observed {
            if !Arc::ptr_eq(&process.image, &image) || instances.iter().any(|p| p.pid == process.pid)
                || !frame(*hwnd).is_some_and(|f| f.pid == process.pid) || !process.current(&owner)
            {
                continue;
            }
            instances.push(Arc::clone(process));
        }
        if !instances.is_empty() {
            result.push(AppIdentity {
                id: image.id.clone(), name: image.name.clone(), path: image.path.clone(),
                image, owner: owner.clone(), processes: instances, registration: None,
            });
        }
    }
    if include_registered && result.len() < 200 {
        registered::append(&mut result, &owner, current)?;
    }
    result.sort_by_cached_key(|app| (app.name.to_lowercase(), app.path.to_lowercase()));
    if !current() { return Err(CANCELLED); }
    if !owner.current() { return Err(SESSION); }
    Ok(result)
}

#[derive(Clone)]
pub(super) struct WindowIdentity {
    pub(super) hwnd: isize,
    pub(super) pid: u32,
    pub(super) title: String,
    pub(super) x: i32,
    pub(super) y: i32,
    pub(super) width: i32,
    pub(super) height: i32,
    owner: Owner,
    process: Arc<Process>,
    original: Frame,
    caption: String,
}

// The sole window-caption read. Its callers must have an explicit, live
// approval for this app. Never query by an arbitrary executable path or PID.
fn caption(
    owner: &Owner, process: &Process, expected: &Frame, current: &dyn Fn() -> bool,
) -> Option<String> {
    let valid = || current() && expected.pid == process.pid && owner.current()
        && process.current(owner) && frame(expected.hwnd).as_ref() == Some(expected) && current();
    if !valid() { return None; }
    let mut buffer = [0u16; 514];
    let length = unsafe { GetWindowTextW(HWND(expected.hwnd as *mut _), &mut buffer) };
    if length <= 0 || length > 512 || !valid() { return None; }
    let text = String::from_utf16(&buffer[..length as usize]).ok()?;
    policy::title_allowed(&text).then_some(text)
}

fn clean(title: &str) -> String {
    let mut output = String::new();
    let mut units = 0;
    for c in title.chars() {
        units += c.len_utf16();
        if units > 200 { break; }
        output.push(if policy::displayable(c) { c } else { ' ' });
    }
    output
}

impl WindowIdentity {
    fn matches(&self, current: &dyn Fn() -> bool) -> bool {
        let f = &self.original;
        self.hwnd == f.hwnd && self.pid == f.pid && self.x == f.x && self.y == f.y
            && self.width == f.width && self.height == f.height && self.title == clean(&self.caption)
            && caption(&self.owner, &self.process, f, current).as_deref() == Some(self.caption.as_str())
    }

    // The caller also checks its own operation/approval lifetime on both
    // sides. This method verifies the original native identity, not consent.
    pub(super) fn current(&self) -> bool { self.matches(&|| true) }

    pub(super) fn current_if(&self, approved: &dyn Fn() -> bool) -> bool {
        self.matches(approved)
    }
}

pub(super) fn windows(
    app: &AppIdentity, current: &dyn Fn() -> bool,
) -> Result<Vec<WindowIdentity>, &'static str> {
    if !current() { return Err(CANCELLED); }
    if !app.current() { return Err(STALE); }
    let mut results = Vec::new();
    for hwnd in handles()? {
        if !current() { return Err(CANCELLED); }
        let Some(view) = frame(hwnd) else { continue };
        let Some(process) = app.processes.iter().find(|p|
            p.pid == view.pid && Arc::ptr_eq(&p.image, &app.image)) else { continue };
        let Some(text) = caption(&app.owner, process, &view, current) else { continue };
        results.push(WindowIdentity {
            hwnd, pid: view.pid, title: clean(&text), x: view.x, y: view.y,
            width: view.width, height: view.height, owner: app.owner.clone(),
            original: view, process: Arc::clone(process), caption: text,
        });
        if results.len() == 40 { break; }
    }
    if !current() { return Err(CANCELLED); }
    if results.iter().any(|window| !window.matches(current)) || !app.current() { return Err(STALE); }
    if !current() { return Err(CANCELLED); }
    Ok(results)
}
