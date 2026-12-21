//! Read the accessibility properties of the active native window on demand.
//! Only shell headings and control metadata are copied into the public result.
use super::owned_visible;
use serde_json::{json, Value};
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    time::Instant,
};
use windows::{
    core::Interface,
    Win32::{
        Foundation::{HWND, POINT, RECT},
        Graphics::Gdi::ClientToScreen,
        System::Com::{
            CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
            COINIT_MULTITHREADED,
        },
        UI::{Accessibility::*, WindowsAndMessaging::GetClientRect},
    },
};

fn clean(value: String) -> String {
    let mut result = String::new();
    let mut units = 0;
    for word in value.split_whitespace() {
        if !result.is_empty() && units < 160 {
            result.push(' ');
            units += 1;
        }
        for c in word.chars().filter(|c| !c.is_control()) {
            if units + c.len_utf16() > 160 {
                return result;
            }
            result.push(c);
            units += c.len_utf16();
        }
        if units == 160 {
            break;
        }
    }
    result
}
struct Metadata {
    headings: Vec<String>,
    controls: Vec<Value>,
    truncated: bool,
}
struct Client {
    area: RECT,
    origin: POINT,
    width: f64,
    height: f64,
}
impl Client {
    fn bounds(&self, rect: RECT) -> Option<Value> {
        let (ox, oy) = (i64::from(self.origin.x), i64::from(self.origin.y));
        let (left, top, right, bottom) = (
            i64::from(rect.left) - ox,
            i64::from(rect.top) - oy,
            i64::from(rect.right) - ox,
            i64::from(rect.bottom) - oy,
        );
        let w = i64::from(self.area.right);
        let h = i64::from(self.area.bottom);
        if left >= right || top >= bottom || left >= w || top >= h || right <= 0 || bottom <= 0 {
            return None;
        }
        let x = self.width / w as f64;
        let y = self.height / h as f64;
        Some(
            json!({"x":(left as f64*x).round(),"y":(top as f64*y).round(),
                    "width":((right-left) as f64*x).round(),"height":((bottom-top) as f64*y).round()}),
        )
    }
}
#[allow(non_upper_case_globals)] // Windows SDK control-type constants
fn role(kind: UIA_CONTROLTYPE_ID) -> Option<&'static str> {
    match kind {
        UIA_ButtonControlTypeId | UIA_SplitButtonControlTypeId => Some("button"),
        UIA_TabItemControlTypeId => Some("tab"),
        UIA_HyperlinkControlTypeId => Some("a"),
        UIA_EditControlTypeId => Some("input"),
        UIA_ComboBoxControlTypeId => Some("select"),
        UIA_CheckBoxControlTypeId => Some("checkbox"),
        UIA_RadioButtonControlTypeId => Some("radio"),
        _ => None,
    }
}
#[allow(non_upper_case_globals)] // Windows SDK control-type constants
// The caller supplies the shell HWND as an opaque value to one bounded MTA
// worker. COM interfaces are created, used and released on that worker before
// CoUninitialize. Visibility, PID and root handle checks reject foreign roots.
// HWND reuse within the process can still race these checks, so the result is
// advisory and is discarded on timeout. It cannot authorize an action.
unsafe fn collect(raw: isize, width: f64, height: f64, deadline: Instant) -> Option<Metadata> {
    if !owned_visible(raw) || Instant::now() >= deadline {
        return None;
    }
    CoInitializeEx(None, COINIT_MULTITHREADED).ok().ok()?;
    struct Com;
    impl Drop for Com {
        fn drop(&mut self) {
            unsafe { CoUninitialize() }
        }
    }
    let _com = Com;
    let hwnd = HWND(raw as *mut _);
    let mut area = RECT::default();
    GetClientRect(hwnd, &mut area).ok()?;
    let mut origin = POINT::default();
    if !ClientToScreen(hwnd, &mut origin).as_bool() || area.right <= 0 || area.bottom <= 0 {
        return None;
    }
    let client = Client {
        area,
        origin,
        width,
        height,
    };
    let api: IUIAutomation = CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER).ok()?;
    let bounded = api.cast::<IUIAutomation2>().ok()?;
    bounded.SetConnectionTimeout(300).ok()?;
    bounded.SetTransactionTimeout(300).ok()?;
    let tree = api.ControlViewWalker().ok()?;
    let root = api.ElementFromHandle(hwnd).ok()?;
    let owner = std::process::id() as i32;
    if root.CurrentProcessId().ok()? != owner || root.CurrentNativeWindowHandle().ok()? != hwnd {
        return None;
    }
    let mut stack = vec![(root, true, 0usize)];
    let mut visited = 0;
    let mut data = Metadata {
        controls: vec![],
        headings: vec![],
        truncated: false,
    };
    while let Some((el, is_root, depth)) = stack.pop() {
        if Instant::now() >= deadline || visited >= 1200 {
            data.truncated = true;
            break;
        }
        visited += 1;
        if !is_root {
            if let Ok(next) = tree.GetNextSiblingElement(&el) {
                stack.push((next, false, depth));
            }
            let owned = el.CurrentProcessId().ok() == Some(owner);
            let Some(handle) = el.CurrentNativeWindowHandle().ok() else {
                continue;
            };
            if !owned || (!handle.is_invalid() && handle != hwnd) {
                continue;
            }
        }
        let Some(kind) = el.CurrentControlType().ok() else {
            continue;
        };
        if !is_root
            && (kind == UIA_DocumentControlTypeId
                || kind == UIA_WindowControlTypeId
                || el.CurrentIsPassword().map_or(true, |p| p.as_bool()))
        {
            continue;
        }
        let mut control = role(kind);
        if kind == UIA_ButtonControlTypeId
            && el.CurrentAriaRole().is_ok_and(|r| r.to_string() == "switch") {
            control=Some("switch");
        }
        if kind == UIA_EditControlTypeId && el.CurrentAriaProperties().is_ok_and(|properties|
            properties.to_string().split(';').any(|property|property=="multiline=true")) {
            control=Some("textarea");
        }
        let heading = kind == UIA_TextControlTypeId
            && el
                .cast::<IUIAutomationElement8>()
                .ok()
                .and_then(|e| e.CurrentHeadingLevel().ok())
                .is_some_and(|v| v != HeadingLevel_None);
        if (control.is_some() || heading) && el.CurrentIsOffscreen().is_ok_and(|v| !v.as_bool()) {
            if let Some(bounds) = el
                .CurrentBoundingRectangle()
                .ok()
                .and_then(|r| client.bounds(r))
            {
                let label = clean(el.CurrentName().unwrap_or_default().to_string());
                if heading && !label.is_empty() && data.headings.len() < 40 {
                    data.headings.push(label);
                } else if let Some(role) = control {
                    if data.controls.len() >= 160 {
                        data.truncated = true;
                        break;
                    }
                    let id = clean(el.CurrentAutomationId().unwrap_or_default().to_string());
                    let selected = el
                        .GetCurrentPatternAs::<IUIAutomationSelectionItemPattern>(
                            UIA_SelectionItemPatternId,
                        )
                        .ok()
                        .and_then(|p| p.CurrentIsSelected().ok())
                        .map(|x| x.as_bool())
                        .or_else(||{
                            let state=el.GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId).ok()?.CurrentToggleState().ok()?;
                            if state==ToggleState_On {Some(true)} else if state==ToggleState_Off {Some(false)} else {None}
                        });
                    // Treat unavailable enabled state conservatively rather than discarding the entire tree.
                    let disabled = el.CurrentIsEnabled().map_or(true, |enabled| !enabled.as_bool());
                    data.controls.push(json!({"id":id,"role":role,"label":label,"visible":true,"disabled":disabled,"selected":selected,"bounds":bounds}));
                }
            }
        }
        // Text and interactive controls cannot own a nested shell group. In
        // particular never traverse a text editor's contents or a browser document.
        if depth < 64
            && control.is_none()
            && kind != UIA_TextControlTypeId
            && (is_root
                || matches!(
                    kind,
                    UIA_GroupControlTypeId
                        | UIA_PaneControlTypeId
                        | UIA_CustomControlTypeId
                        | UIA_ListControlTypeId
                        | UIA_TabControlTypeId
                        | UIA_ToolBarControlTypeId
                        | UIA_ListItemControlTypeId
                ))
        {
            if let Ok(first) = tree.GetFirstChildElement(&el) {
                stack.push((first, false, depth + 1));
            }
        }
    }
    (owned_visible(raw) && !data.controls.is_empty()).then_some(data)
}
pub(super) fn extend(raw: isize, frame: &mut Value, deadline: Instant) -> bool {
    static ACTIVE: AtomicBool = AtomicBool::new(false);
    let Some((width, height)) = frame["viewport"]["width"]
        .as_f64()
        .zip(frame["viewport"]["height"].as_f64())
    else {
        return false;
    };
    if Instant::now() >= deadline
        || ACTIVE
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
    {
        return false;
    }
    struct Release;
    impl Drop for Release {
        fn drop(&mut self) {
            ACTIVE.store(false, Ordering::Release);
        }
    }
    let guard = Release;
    let (tx, rx) = mpsc::sync_channel(1);
    if std::thread::Builder::new()
        .name("MuseBench shell accessibility".into())
        .spawn(move || {
            let _guard = guard;
            let data = unsafe { collect(raw, width, height, deadline) };
            let _ = tx.try_send(data);
        })
        .is_err()
    {
        return false;
    }
    let Some(wait) = deadline.checked_duration_since(Instant::now()) else {
        return false;
    };
    let Ok(Some(mut data)) = rx.recv_timeout(wait) else {
        return false;
    };
    // Measured GPUI headings remain useful when the provider represents a
    // heading as a plain text element without the Windows heading property.
    if let Some(headings) = frame["headings"].as_array_mut() {
        for heading in data.headings {
            if headings.len() < 40 && !headings.iter().any(|h| h.as_str() == Some(&heading)) {
                headings.push(json!(heading));
            }
        }
    }
    if let Some(measured)=frame["controls"].as_array() {
        for native in &mut data.controls {
            let Some(known)=measured.iter().find(|old| {
                old["role"]==native["role"] && old["label"]==native["label"] &&
                (native["id"].as_str().is_none_or(str::is_empty) || old["id"]==native["id"])
            }) else {continue;};
            if native["id"].as_str().is_none_or(str::is_empty) {native["id"]=known["id"].clone();}
            if native["selected"].is_null() {native["selected"]=known["selected"].clone();}
        }
    }
    frame["controls"] = json!(data.controls);
    frame["controlsTruncated"] = json!(data.truncated);
    frame["source"] = json!("MuseBench native shell accessibility and measured headings");
    true
}
