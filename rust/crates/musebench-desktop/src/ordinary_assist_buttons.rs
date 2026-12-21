//! Private observation identities. Never serialize runtime IDs, class names,
//! automation IDs or provider interfaces into the model-facing inventory.
use super::*;
use std::{ffi::c_void, ptr::null_mut};
use windows::Win32::{
    Foundation::POINT,
    System::Com::SAFEARRAY,
    UI::WindowsAndMessaging::{GetForegroundWindow, WindowFromPoint},
};

const HOLD: Duration = Duration::from_secs(120);
const MAX_RUNTIME_PARTS: usize = 64;
const UNCERTAIN: &str = "The control request may have been delivered. Check the app before continuing.";

pub(super) struct Observation {
    window: WindowIdentity,
    nodes: Vec<Node>,
    expires: Instant,
    used: AtomicBool,
}

#[derive(PartialEq, Eq)]
struct Node {
    runtime: Vec<i32>,
    parent: Option<usize>,
    handle: isize,
    class: String,
    automation_id: String,
    name: String,
    role: &'static str,
    enabled: bool,
    invocable: bool,
    editable: bool,
    key_target: bool,
    bounds: [i32; 4],
}

// The desktop crate uses Win32_System_Com, without depending on the much
// larger Ole/Variant bindings. GetRuntimeId transfers one owned SAFEARRAY.
#[link(name = "oleaut32")]
unsafe extern "system" {
    fn SafeArrayDestroy(array: *mut SAFEARRAY) -> i32;
    fn SafeArrayGetDim(array: *mut SAFEARRAY) -> u32;
    fn SafeArrayGetElemsize(array: *mut SAFEARRAY) -> u32;
    fn SafeArrayGetVartype(array: *mut SAFEARRAY, kind: *mut u16) -> i32;
    fn SafeArrayGetLBound(array: *mut SAFEARRAY, dim: u32, low: *mut i32) -> i32;
    fn SafeArrayGetUBound(array: *mut SAFEARRAY, dim: u32, high: *mut i32) -> i32;
    fn SafeArrayGetElement(array: *mut SAFEARRAY, index: *const i32, out: *mut c_void) -> i32;
}

struct OwnedId(*mut SAFEARRAY);
impl Drop for OwnedId {
    fn drop(&mut self) { unsafe { SafeArrayDestroy(self.0); } }
}

// Runtime IDs are opaque signed integers. Compare the whole sequence,
// including its length, without interpreting prefixes or deriving a HWND.
unsafe fn runtime_id(element: &IUIAutomationElement) -> Option<Vec<i32>> {
    let array = element.GetRuntimeId().ok()?;
    if array.is_null() { return None; }
    let _owned = OwnedId(array);
    let (mut vt, mut low, mut high) = (0u16, 0i32, 0i32);
    if SafeArrayGetDim(array) != 1 || SafeArrayGetElemsize(array) != 4
        || SafeArrayGetVartype(array, &mut vt) != 0 || vt != 3 // VT_I4
        || SafeArrayGetLBound(array, 1, &mut low) != 0 || low != 0
        || SafeArrayGetUBound(array, 1, &mut high) != 0
        || !(0..MAX_RUNTIME_PARTS as i32).contains(&high)
    {
        return None;
    }
    let mut result = Vec::with_capacity(high as usize + 1);
    for index in 0..=high {
        let mut part = 0i32;
        if SafeArrayGetElement(array, &index, (&mut part as *mut i32).cast()) != 0 { return None; }
        result.push(part);
    }
    Some(result)
}

fn restricted(text: &str) -> bool {
    if sensitive(text) || clean(text) != text { return true; }
    let compact: String = text.chars().filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_lowercase()).collect();
    ["security", "credential", "signin", "login", "passkey", "unlock", "authentication",
        "authorize", "authorization", "accessrequest", "permission", "elevat", "administrator",
        "approval", "consent", "privilege", "verifyidentity", "verifyyour", "verification",
        "windowshello", "accountcontrol", "antivirus", "firewall", "certificate", "protected",
        "smartscreen", "payment", "checkout", "recoverykey", "passcode", "password",
        "passphrase", "authcode", "token", "trustthis", "allowthis", "grantaccess",
        "commandprompt", "administratorrights", "twofactor", "webauthn", "dialog",
        "credui", "windowsdefender", "elevation", "credentialui", "unlockaccount",
        "signinrequest", "approveaccess", "chooseaccount", "securedesktop", "uacprompt",
        "commandline", "console", "powershell", "commandpalette", "scriptinput",
        "addressbar", "omnibox", "urlbar", "authenticator", "securityquestion",
        "masterkey", "privatekey", "certificaterequest", "passwordbox", "pinentry",
        "pininput", "pinedit", "pinbox", "otpedit", "otpinput", "otpbox", "pwdinput",
        "pwdedit", "pwdbox", "carddetails", "securityprompt", "authprompt"]
        .iter().any(|word| compact.contains(*word))
}

pub(super) unsafe fn edit_label(
    guard: &Guard, el: &IUIAutomationElement, metadata: &Metadata, automation_id: String,
) -> Option<Label> {
    if !metadata.enabled || metadata.password || automation_id.trim().is_empty()
        || automation_id.trim() != automation_id || restricted(&automation_id)
        || !el.CurrentIsKeyboardFocusable().ok()?.as_bool()
    {
        return None;
    }
    guard.visible().ok()?;
    let class = el.CurrentClassName().ok()?;
    if class.is_empty() || class.len() > 200 { return None; }
    let class = String::from_utf16(&class).ok()?;
    if restricted(&class) || class.starts_with('#') { return None; }
    if !metadata.handle.is_invalid() && metadata.handle != guard.hwnd() {
        use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetWindowLongW, GWL_STYLE};
        let mut native = [0u16; 256];
        let len = GetClassNameW(metadata.handle, &mut native);
        if len <= 0 || len as usize >= native.len() - 1 { return None; }
        let native = String::from_utf16(&native[..len as usize]).ok()?.to_ascii_lowercase();
        if restricted(&native) || native.starts_with('#') { return None; }
        if native == "edit" || native.starts_with("richedit") || native.contains(".edit.") {
            let style = GetWindowLongW(metadata.handle, GWL_STYLE);
            // ES_PASSWORD and ES_READONLY must agree with the provider.
            if style == 0 || style & (0x20 | 0x800) != 0 { return None; }
        }
    }
    guard.visible().ok()?;
    let pattern = el.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId).ok()?;
    if pattern.CurrentIsReadOnly().ok()?.as_bool() || el.CurrentIsPassword().ok()?.as_bool() {
        return None;
    }
    // A synthetic label identifies the exact reviewed rectangle without
    // exposing the field's accessible name, contents, or automation ID.
    Some(Label {
        name: format!("Text field at {}, {} ({} × {})",
            metadata.x, metadata.y, metadata.width, metadata.height),
        automation_id, exact: true,
    })
}

impl Node {
    unsafe fn read(
        guard: &Guard,
        element: &IUIAutomationElement,
        meta: &Metadata,
        label: &Label,
        parent: Option<usize>,
    ) -> Option<Self> {
        if !label.exact || meta.password || restricted(&label.name) || restricted(&label.automation_id)
            || parent.is_none() && (meta.role != "Window" || label.name != guard.window.title)
        {
            return None;
        }
        guard.visible().ok()?;
        let extended = element.cast::<IUIAutomationElement9>().ok()?;
        if extended.CurrentIsDialog().ok()?.as_bool() || !element.CurrentIsControlElement().ok()?.as_bool() {
            return None;
        }
        guard.visible().ok()?;
        let class = element.CurrentClassName().ok()?;
        if class.len() > 200 { return None; }
        let class = String::from_utf16(&class).ok()?;
        if class.starts_with('#') || restricted(&class) { return None; }
        guard.visible().ok()?;
        let runtime = runtime_id(element)?;
        let mut node = Self {
            runtime, parent, handle: meta.handle.0 as isize, class,
            automation_id: label.automation_id.clone(), name: label.name.clone(),
            role: meta.role, enabled: meta.enabled,
            invocable: false, editable: meta.role == "Edit" && meta.enabled, key_target: false,
            bounds: [meta.x, meta.y, meta.width, meta.height],
        };
        if node.button() {
            guard.visible().ok()?;
            node.invocable = element.GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId).is_ok();
        }
        if node.invocable || node.editable {
            guard.visible().ok()?;
            node.key_target = element.CurrentIsKeyboardFocusable().is_ok_and(|v| v.as_bool());
        }
        Some(node)
    }

    fn button(&self) -> bool {
        if self.role != "Button" || !self.enabled || self.name.is_empty() || self.name.trim() != self.name
            || self.name.encode_utf16().count() > 120
        {
            return false;
        }
        !self.restricted_activation()
    }

    // Exclude ambiguous confirmation, access and executable-launch verbs
    // even if a provider failed to mark its top-level window as a dialog.
    fn restricted_activation(&self) -> bool {
        self.name.split(|c: char| !c.is_alphanumeric()).any(|word| matches!(
            word.to_ascii_lowercase().as_str(),
            "yes" | "ok" | "approve" | "allow" | "grant" | "accept" | "trust" | "verify"
                | "confirm" | "authenticate" | "authorize" | "install" | "run" | "launch"
                | "execute" | "elevate" | "purchase" | "pay" | "transfer"
        ))
    }

    fn contains(&self, child: &Node) -> bool {
        let [x, y, w, h] = self.bounds.map(i64::from);
        let [a, b, c, d] = child.bounds.map(i64::from);
        a >= x && b >= y && a + c <= x + w && b + d <= y + h
    }

    fn overlaps(&self, other: &Node) -> bool {
        let [x, y, w, h] = self.bounds.map(i64::from);
        let [a, b, c, d] = other.bounds.map(i64::from);
        x < a + c && a < x + w && y < b + d && b < y + h
    }
}

pub(super) struct Scan {
    complete: bool,
    nodes: Vec<Node>,
    candidates: Vec<usize>,
}
impl Scan {
    pub(super) unsafe fn new(guard: &Guard, root: &IUIAutomationElement) -> Self {
        let complete = !restricted(&guard.window.title) && guard.visible().is_ok()
            && root.GetCurrentPatternAs::<IUIAutomationWindowPattern>(UIA_WindowPatternId)
                .and_then(|pattern| pattern.CurrentIsModal()).is_ok_and(|modal| !modal.as_bool());
        Self { complete, nodes: Vec::new(), candidates: Vec::new() }
    }

    pub(super) fn deny(&mut self) { self.complete = false; }

    // The generated getter maps S_OK + null (end of list) to a Rust error.
    // Read the HRESULT explicitly so a failed call cannot masquerade as a
    // complete enumeration and hide another matching button or a prompt.
    pub(super) unsafe fn related(
        &mut self,
        client: &Client,
        element: &IUIAutomationElement,
        first: bool,
    ) -> Option<IUIAutomationElement> {
        let table = Interface::vtable(&client.tree);
        let getter = if first { table.GetFirstChildElementBuildCache } else { table.GetNextSiblingElementBuildCache };
        let mut raw = null_mut();
        let result = getter(Interface::as_raw(&client.tree), Interface::as_raw(element),
            Interface::as_raw(&client.cache), &mut raw);
        let next = (!raw.is_null()).then(|| IUIAutomationElement::from_raw(raw));
        if result.0 != 0 { self.deny(); return None; }
        next
    }

    pub(super) unsafe fn record(
        &mut self,
        guard: &Guard,
        original: &IUIAutomationElement,
        element: &IUIAutomationElement,
        meta: &Metadata,
        label: Option<&Label>,
        parent: Option<usize>,
    ) {
        if !self.complete { return; }
        let Some(node) = label.and_then(|value| Node::read(guard, element, meta, value, parent)) else {
            self.deny();
            return;
        };
        if guard.visible().is_err() || runtime_id(original).as_ref() != Some(&node.runtime)
            || self.nodes.iter().any(|old| old.runtime == node.runtime)
        {
            self.deny();
            return;
        }
        if node.invocable || node.editable || node.key_target {
            self.candidates.push(self.nodes.len());
        }
        self.nodes.push(node);
    }

    pub(super) fn finish(self, guard: &Guard) -> Vec<ButtonTarget> {
        if !self.complete || self.candidates.is_empty() { return Vec::new(); }
        let observation = Arc::new(Observation {
            window: guard.window.clone(), nodes: self.nodes, expires: Instant::now() + HOLD,
            used: AtomicBool::new(false),
        });
        let nodes = &observation.nodes;
        // An edit or Enter in another control can activate a default button.
        // Do not expose either input operation on a possible prompt.
        let input_allowed = !nodes.iter().any(|node| matches!(node.role, "Button" | "SplitButton")
            && node.restricted_activation());
        let keys: Vec<String> = nodes.iter().map(|node| node.name.chars()
            .filter(|c| !c.is_whitespace() && !matches!(*c, '&' | '_')).collect::<String>().to_lowercase()).collect();
        self.candidates.into_iter().filter_map(|index| {
            let button = &nodes[index];
            if !input_allowed && !button.invocable { return None; }
            if keys[index].is_empty() || nodes.iter().enumerate().any(|(i, other)| {
                index != i && ((matches!(other.role, "Button" | "Edit") && button.overlaps(other))
                    || (other.role == button.role && keys[index] == keys[i])
                    || (button.editable && other.editable && button.automation_id == other.automation_id))
            }) { return None; }
            let mut at = button;
            while let Some(parent) = at.parent {
                let ancestor = nodes.get(parent)?;
                if !ancestor.enabled || !ancestor.contains(at) || matches!(ancestor.role, "Button" | "Edit") {
                    return None;
                }
                at = ancestor;
            }
            Some(ButtonTarget {
                reference: format!("e{index}"), label: button.name.clone(), index,
                invocable: button.invocable, editable: input_allowed && button.editable,
                key_target: input_allowed && button.key_target,
                observation: observation.clone(),
            })
        }).collect()
    }
}

#[path = "ordinary_assist_input.rs"]
mod input;
include!("ordinary_assist_button_invoke.rs");
