//! Input for one approved action on the owning WebView2 page. No script,
//! clipboard, OS events, arbitrary key combinations or alternate targets.
use super::*;

// The write methods used here return an empty object. A missing or unexpected
// response is indeterminate, never a reason to replay the action.
fn acknowledged(value: Value) -> Result<(), ()> {
    value.as_object().is_some_and(|v| v.is_empty()).then_some(()).ok_or(())
}

pub(super) async fn focused(page: &Page, targets: &[Target]) -> Result<Target, ()> {
    if targets.is_empty() || targets.len() > 40 {
        return Err(());
    }
    // The DOM reader applies the same credential, frame, ancestor and
    // visibility rules as inspection. Focus alone grants no new reference.
    let current = dom::focused(page).await?;
    let mut matching = targets.iter().filter(|target| target.backend == current.backend);
    let reviewed = matching.next().ok_or(())?;
    if matching.next().is_some() || current.backend <= 0 || &current != reviewed
        || !(current.editable || current.clickable)
    {
        return Err(());
    }
    Ok(current)
}

// A focus listener can redirect input, replace the field or change its type.
// Rebuild the reviewed target and finish with an independent top-document
// focus lookup. Never send input to the body, a frame, or an unknown field.
async fn verify_focus(page: &Page, target: &Target, text: Option<&str>) -> Result<(), ()> {
    dom::resolve(page, target).await?;
    focused(page, std::slice::from_ref(target)).await?;
    let doc = page.call("DOM.getDocument", json!({"depth":0,"pierce":false})).await?;
    if doc["root"]["nodeType"] != 9 {
        return Err(());
    }
    let root = doc["root"]["nodeId"].as_i64().filter(|id| *id > 0).ok_or(())?;
    let query = json!({"nodeId":root,"selector":":focus"});
    let id = page.call("DOM.querySelector", query).await?["nodeId"]
        .as_i64().filter(|id| *id > 0).ok_or(())?;
    let described = page.call("DOM.describeNode", json!({"nodeId":id,"depth":0,"pierce":false})).await?;
    let node = &described["node"];
    if node["nodeType"] != 1 || node["backendNodeId"].as_i64() != Some(target.backend)
        || node.get("contentDocument").is_some() || node.get("frameId").is_some()
    {
        return Err(());
    }
    let tag = node["localName"].as_str().ok_or(())?;
    if matches!(tag, "html" | "body" | "iframe" | "frame" | "object" | "embed") {
        return Err(());
    }
    let attrs = dom::attributes(node)?;
    let kind = attrs.get("type").copied().unwrap_or_default().to_ascii_lowercase();
    if let (Some(text), Some(limit)) = (text, attrs.get("maxlength")) {
        if text.encode_utf16().count() > limit.parse::<usize>().map_err(|_| ())? {
            return Err(());
        }
    }
    if tag == "input" && matches!(kind.as_str(), "password" | "file" | "hidden") {
        return Err(());
    }
    if text.is_some() && !(tag == "textarea" || tag == "input"
        && matches!(kind.as_str(), "" | "text" | "search" | "email" | "url" | "tel"))
    {
        return Err(());
    }
    // Include the mutable field category in the last lookup as well as
    // checking identity. No selector or key sequence comes from page text.
    let selector = if text.is_some() {
        concat!(
            ":focus:is(textarea,input:not([type]),input[type=text i],input[type=search i],",
            "input[type=email i],input[type=url i],input[type=tel i])",
            ":not(:disabled,[readonly],[inert],[hidden],[aria-disabled=true i],[aria-readonly=true i])",
            ":not([autocomplete*=cc- i],[autocomplete~=current-password i],[autocomplete~=new-password i],",
            "[autocomplete~=one-time-code i],[autocomplete~=username i],[autocomplete~=webauthn i])"
        )
    } else {
        concat!(
            ":focus:not(:disabled,[hidden],[inert],[readonly],[aria-disabled=true i],[aria-readonly=true i],",
            "[type=password i],[type=file i],[type=hidden i],",
            "[autocomplete*=cc- i],[autocomplete~=current-password i],[autocomplete~=new-password i],",
            "[autocomplete~=one-time-code i],[autocomplete~=username i],[autocomplete~=webauthn i])"
        )
    };
    if page.call("DOM.querySelector", json!({"nodeId":root,"selector":selector})).await?["nodeId"]
        .as_i64() != Some(id) {
        return Err(());
    }
    Ok(())
}

async fn click(page: &Page, target: &Target) -> Result<(), ()> {
    if !target.clickable || target.backend <= 0 || target.x < 0 || target.y < 0 {
        return Err(());
    }
    let (x, y) = (target.x, target.y);
    dom::resolve(page, target).await?;
    acknowledged(page.call("Input.dispatchMouseEvent", json!({
        "type":"mouseMoved", "x":x, "y":y, "button":"none", "buttons":0
    })).await?)?;
    // Hover may have moved the reviewed control or opened an overlay.
    dom::resolve(page, target).await?;
    let press = page.call("Input.dispatchMouseEvent", json!({
        "type":"mousePressed", "x":x, "y":y, "button":"left", "buttons":1, "clickCount":1
    })).await.and_then(acknowledged);
    let confirmed = press.is_ok() && dom::resolve(page, target).await.is_ok();
    // If a press was attempted, try one release even after an uncertain reply.
    // Never click a replacement element. Cleanup obeys the same page fence.
    let (rx, ry, count) = if confirmed { (x, y, 1) } else { (-1, -1, 0) };
    let release = page.call("Input.dispatchMouseEvent", json!({
        "type":"mouseReleased", "x":rx, "y":ry, "button":"left", "buttons":0, "clickCount":count
    })).await.and_then(acknowledged);
    if !confirmed {
        return Err(());
    }
    release
}

async fn insert(page: &Page, target: &Target, text: &str) -> Result<(), ()> {
    if !target.editable || target.backend <= 0 || text.is_empty()
        || text.encode_utf16().take(4001).count() > 4000
        || text.bytes().any(|b| matches!(b, 0..=8 | 11..=31 | 127))
    {
        return Err(());
    }
    dom::resolve(page, target).await?;
    acknowledged(page.call("DOM.focus", json!({"backendNodeId":target.backend})).await?)?;
    verify_focus(page, target, Some(text)).await?;
    acknowledged(page.call("Input.insertText", json!({"text":text})).await?)
}

async fn key(page: &Page, target: &Target, name: &str) -> Result<(), ()> {
    let vk = match name {
        "Backspace" => 8,
        "Tab" => 9,
        "Enter" => 13,
        "Escape" => 27,
        "PageUp" => 33,
        "PageDown" => 34,
        "End" => 35,
        "Home" => 36,
        "ArrowLeft" => 37,
        "ArrowUp" => 38,
        "ArrowRight" => 39,
        "ArrowDown" => 40,
        "Delete" => 46,
        _ => return Err(()),
    };
    verify_focus(page, target, None).await?;
    let mut down = json!({
        "type":"rawKeyDown", "key":name, "code":name, "windowsVirtualKeyCode":vk,
        "modifiers":0, "autoRepeat":false
    });
    if name == "Enter" {
        // Send the return character in the same event, never as a second
        // insert that might land on a newly focused control.
        down["type"] = json!("keyDown");
        down["text"] = json!("\r");
        down["unmodifiedText"] = json!("\r");
    }
    let press = page.call("Input.dispatchKeyEvent", down).await.and_then(acknowledged);
    // Tab can intentionally move focus. Only release the same key, with no
    // text or modifiers, on the same approved page even if the reply was lost.
    let release = page.call("Input.dispatchKeyEvent", json!({
        "type":"keyUp", "key":name, "code":name, "windowsVirtualKeyCode":vk, "modifiers":0
    })).await.and_then(acknowledged);
    press.and(release)
}

pub(super) async fn submit(
    page: &Page, action: &Action, target: Option<&Target>,
) -> Result<(), ()> {
    match (action, target) {
        (Action::BrowserClick { .. }, Some(target)) => click(page, target).await,
        (Action::BrowserType { text, .. }, Some(target)) => insert(page, target, text).await,
        (Action::BrowserKey { key: name, .. }, Some(target)) => key(page, target, name).await,
        (Action::BrowserScroll { x, y, .. }, None)
            if (-2000..=2000).contains(x) && (-2000..=2000).contains(y) => {
                acknowledged(page.call("Input.dispatchMouseEvent", json!({
                    "type":"mouseWheel", "x":1, "y":1, "buttons":0, "deltaX":x, "deltaY":y
                })).await?)
            }
        _ => Err(()),
    }
}
