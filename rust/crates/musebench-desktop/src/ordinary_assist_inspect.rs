//! Window-scoped UIA metadata. A displayed row number never authorizes an
//! action. All eligible controls share a private one-use observation.
use super::Action;
use super::catalog::WindowIdentity;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    },
    time::{Duration, Instant},
};
use windows::{
    core::Interface,
    Win32::{
        Foundation::{HWND, RECT},
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
        UI::{
            Accessibility::*,
            WindowsAndMessaging::{
                GetAncestor, GetWindowRect, GetWindowThreadProcessId, IsChild, IsIconic,
                IsWindowVisible, GA_ROOT,
            },
        },
    },
};

const LIMIT: usize = 160;
const STALE: &str = "The window or inspection approval changed.";
const UNAVAILABLE: &str = "Accessibility metadata is unavailable for this window.";
const TIMEOUT: &str = "The accessibility provider did not respond in time.";
static ACTIVE: AtomicBool = AtomicBool::new(false);

#[path = "ordinary_assist_buttons.rs"]
mod buttons;

pub(super) struct Inspection {
    pub(super) elements: Vec<Value>,
    pub(super) buttons: Vec<ButtonTarget>,
}

#[derive(Clone)]
pub(super) struct ButtonTarget {
    pub(super) reference: String,
    pub(super) label: String,
    pub(super) invocable: bool,
    pub(super) editable: bool,
    pub(super) key_target: bool,
    index: usize,
    observation: Arc<buttons::Observation>,
}

pub(super) fn invoke(
    window: &WindowIdentity,
    target: &ButtonTarget,
    current: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<(), &'static str> {
    buttons::perform(window, target, buttons::Operation::Invoke, current)
}

pub(super) fn act(
    window: &WindowIdentity,
    target: &ButtonTarget,
    action: &Action,
    current: impl Fn() -> bool + Send + Sync + 'static,
) -> Result<(), &'static str> {
    // The directory owner already checked the window and observation tokens.
    // Never reinterpret a field reference as a button or another action.
    let operation = match action {
        Action::Invoke { reference, .. } if *reference == target.reference =>
            return invoke(window, target, current),
        Action::Type { reference, text, .. } if *reference == target.reference
            && target.editable && Action::valid_text(text) => buttons::Operation::Replace(text),
        Action::Key { reference, key, modifiers, .. } if *reference == target.reference
            && target.key_target && Action::valid_key(key, modifiers) =>
            buttons::Operation::Key(key, modifiers),
        _ => return Err(STALE),
    };
    buttons::perform(window, target, operation, current)
}

struct Admission;
impl Drop for Admission {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

struct Cancel(Arc<AtomicBool>);
impl Drop for Cancel {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

// Do not send the borrowed request guard across threads. Poll it on the
// requesting thread while a dedicated MTA deals with provider callouts.
pub(super) fn inspect(
    window: &WindowIdentity,
    current: &dyn Fn() -> bool,
) -> Result<Inspection, &'static str> {
    if !current() || !window.current_if(current) || !current() { return Err(STALE); }
    ACTIVE.compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .map_err(|_| "An accessibility inspection is still finishing.")?;
    let admission = Admission;
    let deadline = Instant::now() + Duration::from_millis(2500);
    let cancel = Cancel(Arc::new(AtomicBool::new(false)));
    let guard = Guard { window: window.clone(), cancelled: cancel.0.clone(), deadline, foreground: false };
    let (send, receive) = mpsc::sync_channel(1);
    std::thread::Builder::new().name("MuseBench approved accessibility".into()).spawn(move || {
        // Even if a faulty provider ignores its COM timeout, never pile up
        // blocked workers. Its admission belongs to the worker until exit.
        let _admission = admission;
        let data = unsafe {
            Apartment::open().and_then(|_apartment| {
                let client = Client::new()?;
                collect(&guard, &client, None).map(|(inspection, _)| inspection)
            })
        };
        if !guard.cancelled.load(Ordering::Acquire) { let _ = send.try_send(data); }
    }).map_err(|_| UNAVAILABLE)?;
    loop {
        if !current() { return Err(STALE); }
        let left = deadline.checked_duration_since(Instant::now()).ok_or(TIMEOUT)?;
        match receive.recv_timeout(left.min(Duration::from_millis(30))) {
            Ok(result) => {
                if !current() || !window.current_if(current) || !current() { return Err(STALE); }
                if Instant::now() >= deadline { return Err(TIMEOUT); }
                return result;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(UNAVAILABLE),
        }
    }
}

struct Guard {
    window: WindowIdentity,
    cancelled: Arc<AtomicBool>,
    deadline: Instant,
    foreground: bool,
}
impl Guard {
    fn hwnd(&self) -> HWND { HWND(self.window.hwnd as *mut _) }

    fn live(&self) -> Result<(), &'static str> {
        if self.cancelled.load(Ordering::Acquire) { return Err(STALE); }
        if Instant::now() >= self.deadline { return Err(TIMEOUT); }
        if self.foreground && !buttons::foreground(self.hwnd()) {
            self.cancelled.store(true, Ordering::Release);
            return Err(STALE);
        }
        Ok(())
    }

    fn exact(&self) -> Result<(), &'static str> {
        self.live()?;
        if !self.window.current_if(&|| self.live().is_ok()) { return Err(STALE); }
        self.visible()
    }

    fn visible(&self) -> Result<(), &'static str> {
        self.live()?;
        let w = &self.window;
        let hwnd = self.hwnd();
        let mut pid = 0;
        let mut rect = RECT::default();
        let valid = unsafe {
            !hwnd.is_invalid() && w.pid != 0 && w.pid != std::process::id()
                && GetWindowThreadProcessId(hwnd, Some(&mut pid)) != 0 && pid == w.pid
                && GetAncestor(hwnd, GA_ROOT) == hwnd && IsWindowVisible(hwnd).as_bool()
                && !IsIconic(hwnd).as_bool() && GetWindowRect(hwnd, &mut rect).is_ok()
                && rect.left == w.x && rect.top == w.y && w.width > 0 && w.height > 0
                && rect.right.checked_sub(rect.left) == Some(w.width)
                && rect.bottom.checked_sub(rect.top) == Some(w.height)
        };
        if !valid { return Err(STALE); }
        Ok(())
    }

    fn owns(&self, handle: HWND, root: bool) -> bool {
        if handle == self.hwnd() { return true; }
        if root { return false; }
        // Virtual controls have no HWND. The walker must still verify
        // their exact control-view parent and their own process ID.
        if handle.0.is_null() { return true; }
        let mut pid = 0;
        unsafe {
            !handle.is_invalid() && IsChild(self.hwnd(), handle).as_bool()
                && GetAncestor(handle, GA_ROOT) == self.hwnd() && IsWindowVisible(handle).as_bool()
                && GetWindowThreadProcessId(handle, Some(&mut pid)) != 0 && pid == self.window.pid
        }
    }
}

#[allow(non_upper_case_globals)]
fn role(kind: UIA_CONTROLTYPE_ID) -> Option<&'static str> {
    Some(match kind {
        UIA_ButtonControlTypeId => "Button",
        UIA_CalendarControlTypeId => "Calendar",
        UIA_CheckBoxControlTypeId => "CheckBox",
        UIA_ComboBoxControlTypeId => "ComboBox",
        UIA_EditControlTypeId => "Edit",
        UIA_HyperlinkControlTypeId => "Hyperlink",
        UIA_ImageControlTypeId => "Image",
        UIA_ListItemControlTypeId => "ListItem",
        UIA_ListControlTypeId => "List",
        UIA_MenuControlTypeId => "Menu",
        UIA_MenuBarControlTypeId => "MenuBar",
        UIA_MenuItemControlTypeId => "MenuItem",
        UIA_ProgressBarControlTypeId => "ProgressBar",
        UIA_RadioButtonControlTypeId => "RadioButton",
        UIA_ScrollBarControlTypeId => "ScrollBar",
        UIA_SliderControlTypeId => "Slider",
        UIA_SpinnerControlTypeId => "Spinner",
        UIA_StatusBarControlTypeId => "StatusBar",
        UIA_TabControlTypeId => "Tab",
        UIA_TabItemControlTypeId => "TabItem",
        UIA_TextControlTypeId => "Text",
        UIA_ToolBarControlTypeId => "ToolBar",
        UIA_ToolTipControlTypeId => "ToolTip",
        UIA_TreeControlTypeId => "Tree",
        UIA_TreeItemControlTypeId => "TreeItem",
        UIA_CustomControlTypeId => "Custom",
        UIA_GroupControlTypeId => "Group",
        UIA_ThumbControlTypeId => "Thumb",
        UIA_DataGridControlTypeId => "DataGrid",
        UIA_DataItemControlTypeId => "DataItem",
        UIA_DocumentControlTypeId => "Document",
        UIA_SplitButtonControlTypeId => "SplitButton",
        UIA_WindowControlTypeId => "Window",
        UIA_PaneControlTypeId => "Pane",
        UIA_HeaderControlTypeId => "Header",
        UIA_HeaderItemControlTypeId => "HeaderItem",
        UIA_TableControlTypeId => "Table",
        UIA_TitleBarControlTypeId => "TitleBar",
        UIA_SeparatorControlTypeId => "Separator",
        UIA_SemanticZoomControlTypeId => "SemanticZoom",
        UIA_AppBarControlTypeId => "AppBar",
        _ => return None,
    })
}

pub(super) fn sensitive(text: &str) -> bool {
    if text.len() > 4096 { return true; }
    let compact = text.chars().filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase()).collect::<String>();
    ["password", "passcode", "passphrase", "credential", "secret", "apikey", "privatekey",
        "recoveryphrase", "recoverycode", "onetimecode", "verificationcode", "authenticationcode",
        "securitycode", "pincode", "creditcard", "cardnumber", "cvv", "cvc", "consoleprompt",
        "terminal", "developertools", "devtools", "accesstoken", "refreshtoken", "bearer",
        "authenticator", "twofactor"].iter().any(|term| compact.contains(*term))
        || text.split(|c: char| !c.is_ascii_alphanumeric()).any(|word|
            ["pin", "otp", "2fa", "mfa", "token", "pwd"].iter().any(|term| word.eq_ignore_ascii_case(term)))
}

fn clean(text: &str) -> String {
    let mut units = 0;
    text.chars().map(|c| if c.is_control() || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}'
        | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}') {
        ' '
    } else { c }).take_while(|c| { units += c.len_utf16(); units <= 200 }).collect()
}

#[derive(PartialEq)]
struct Metadata {
    role: &'static str,
    handle: HWND,
    enabled: bool,
    password: bool,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}
impl Metadata {
    unsafe fn read(guard: &Guard, el: &IUIAutomationElement, root: bool) -> Option<Self> {
        if u32::try_from(el.CachedProcessId().ok()?).ok()? != guard.window.pid
            || el.CachedIsOffscreen().ok()?.as_bool() { return None; }
        let handle = el.CachedNativeWindowHandle().ok()?;
        if !guard.owns(handle, root) { return None; }
        let role = role(el.CachedControlType().ok()?)?;
        let enabled = el.CachedIsEnabled().ok()?.as_bool();
        if root && !enabled || !root && role == "Window" { return None; }
        let password = el.CachedIsPassword().ok()?.as_bool();
        let bounds = el.CachedBoundingRectangle().ok()?;
        let w = &guard.window;
        let width = bounds.right.checked_sub(bounds.left)?;
        let height = bounds.bottom.checked_sub(bounds.top)?;
        if width <= 0 || height <= 0 || bounds.left < w.x || bounds.top < w.y
            || bounds.right > w.x.checked_add(w.width)? || bounds.bottom > w.y.checked_add(w.height)?
        { return None; }
        Some(Self { role, handle, enabled, password, x: bounds.left, y: bounds.top, width, height })
    }
}

struct Label {
    name: String,
    automation_id: String,
    exact: bool,
}

// Never request a value, text pattern, help string, raw DOM or control
// content. Some providers use the field value as the accessible name, so
// skip even Name for fields and never traverse their descendants. Read
// only IsReadOnly on the Value pattern of a candidate for replacement.
unsafe fn label(guard: &Guard, el: &IUIAutomationElement, metadata: &Metadata) -> Option<Label> {
    if metadata.password || matches!(metadata.role, "ComboBox" | "Document" | "DataItem"
        | "Spinner" | "Slider" | "ProgressBar" | "Calendar" | "ToolTip") { return None; }
    guard.live().ok()?;
    let id = el.CurrentAutomationId().ok()?;
    if id.len() > 1024 { return None; }
    let automation_id = String::from_utf16(&id).ok()?;
    if sensitive(&automation_id) { return None; }
    guard.visible().ok()?;
    if el.CurrentIsPassword().ok()?.as_bool() || el.CurrentIsOffscreen().ok()?.as_bool()
        || role(el.CurrentControlType().ok()?)? != metadata.role { return None; }
    if metadata.role == "Edit" {
        return buttons::edit_label(guard, el, metadata, automation_id);
    }
    guard.live().ok()?;
    let name = el.CurrentName().ok()?;
    if name.len() > 1024 { return None; }
    let name = String::from_utf16(&name).ok()?;
    if sensitive(&name) { return None; }
    let display = clean(&name);
    Some(Label { exact: display == name, name: display, automation_id })
}

struct Apartment;
impl Apartment {
    unsafe fn open() -> Result<Self, &'static str> {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok().map_err(|_| UNAVAILABLE)?;
        Ok(Self)
    }
}
impl Drop for Apartment {
    fn drop(&mut self) { unsafe { CoUninitialize() } }
}

struct Client {
    api: IUIAutomation,
    tree: IUIAutomationTreeWalker,
    cache: IUIAutomationCacheRequest,
}
impl Client {
    unsafe fn new() -> Result<Self, &'static str> {
        let api: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)
            .map_err(|_| UNAVAILABLE)?;
        let bounded = api.cast::<IUIAutomation2>().map_err(|_| UNAVAILABLE)?;
        bounded.SetConnectionTimeout(250).map_err(|_| UNAVAILABLE)?;
        bounded.SetTransactionTimeout(250).map_err(|_| UNAVAILABLE)?;
        let tree = api.ControlViewWalker().map_err(|_| UNAVAILABLE)?;
        let cache = api.CreateCacheRequest().map_err(|_| UNAVAILABLE)?;
        cache.SetTreeScope(TreeScope_Element).map_err(|_| UNAVAILABLE)?;
        for id in [UIA_ProcessIdPropertyId, UIA_NativeWindowHandlePropertyId, UIA_ControlTypePropertyId,
            UIA_IsPasswordPropertyId, UIA_IsOffscreenPropertyId, UIA_IsEnabledPropertyId,
            UIA_BoundingRectanglePropertyId] {
            cache.AddProperty(id).map_err(|_| UNAVAILABLE)?;
        }
        Ok(Self { api, tree, cache })
    }
}

unsafe fn collect(
    guard: &Guard,
    client: &Client,
    retain: Option<usize>,
) -> Result<(Inspection, Option<IUIAutomationElement>), &'static str> {
    let Client { api, tree, cache } = client;
    guard.exact()?;
    let root = api.ElementFromHandleBuildCache(guard.hwnd(), cache).map_err(|_| UNAVAILABLE)?;
    let root_meta = Metadata::read(guard, &root, true).ok_or(UNAVAILABLE)?;
    let mut stack = vec![(root.clone(), None::<(IUIAutomationElement, usize)>, 0usize, 0usize)];
    let mut scan = buttons::Scan::new(guard, &root);
    let mut retained = None;
    let mut rows = Vec::new();
    let mut visited = 0;
    while let Some((el, parent, depth, sibling)) = stack.pop() {
        guard.visible()?;
        if visited >= 512 || rows.len() >= LIMIT { scan.deny(); break; }
        visited += 1;
        if let Some((p, index)) = &parent {
            if sibling < 99 {
                if let Some(next) = scan.related(client, &el, false) {
                    stack.push((next, Some((p.clone(), *index)), depth, sibling + 1));
                }
            } else { scan.deny(); }
            guard.live()?;
            let Ok(actual) = tree.GetParentElement(&el) else { scan.deny(); continue };
            if !api.CompareElements(&actual, p).is_ok_and(|same| same.as_bool()) { scan.deny(); continue; }
        }
        let is_root = parent.is_none();
        let Some(meta) = Metadata::read(guard, &el, is_root) else { scan.deny(); continue };
        let name = if is_root && sensitive(&guard.window.title) { None } else { label(guard, &el, &meta) };
        guard.visible()?;
        let fresh = el.BuildUpdatedCache(cache).map_err(|_| STALE)?;
        if Metadata::read(guard, &fresh, is_root).as_ref() != Some(&meta) { return Err(STALE); }
        let protected = name.is_none();
        let index = rows.len();
        scan.record(guard, &el, &fresh, &meta, name.as_ref(), parent.as_ref().map(|p| p.1));
        if retain == Some(index) { retained = Some(fresh); }
        let reference = format!("e{}", rows.len());
        rows.push(json!({
            "ref": reference, "name": name.as_ref().map_or("Protected control", |v| v.name.as_str()),
            "role": meta.role, "protected": protected, "enabled": meta.enabled,
            "bounds": { "x": meta.x, "y": meta.y, "width": meta.width, "height": meta.height }
        }));
        if !protected && depth < 32 && rows.len() < LIMIT {
            guard.live()?;
            if let Some(child) = scan.related(client, &el, true) {
                if meta.role == "Edit" {
                    // A compound editor could contain an unreviewed prompt
                    // or mirror its content in child labels. Never walk it.
                    scan.deny();
                    if let Some(row) = rows.last_mut() {
                        row["protected"] = Value::Bool(true);
                        row["name"] = Value::String("Protected control".into());
                    }
                } else {
                    stack.push((child, Some((el, index)), depth + 1, 0));
                }
            }
        } else { scan.deny(); }
    }
    guard.exact()?;
    let final_root = api.ElementFromHandleBuildCache(guard.hwnd(), cache).map_err(|_| STALE)?;
    if !api.CompareElements(&root, &final_root).is_ok_and(|same| same.as_bool())
        || Metadata::read(guard, &final_root, true).as_ref() != Some(&root_meta) {
        return Err(STALE);
    }
    guard.exact()?;
    let buttons = scan.finish(guard);
    for target in &buttons {
        let row = rows.get_mut(target.index).ok_or(STALE)?;
        row["invocable"] = Value::Bool(target.invocable);
        row["editable"] = Value::Bool(target.editable);
        row["keyTarget"] = Value::Bool(target.key_target);
    }
    Ok((Inspection { buttons, elements: rows }, retained))
}
