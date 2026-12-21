//! Read-only WebView2 inspection for a single approved page operation. No
//! evaluated script, frame traversal, accessibility values or HTML export.
use super::*;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const CANDIDATES: &str = "a,button,input,textarea,select,[role=button],h1,h2,h3,p,label,summary";
const BLOCKED: &str = concat!(
    "iframe,frame,frameset,object,embed,portal,fencedframe,script,style,template,noscript,",
    "select,option,optgroup,datalist,output,[contenteditable],[role=textbox],[role=combobox],",
    "[hidden],[inert],:disabled,[disabled],[readonly],[aria-hidden=true i],[aria-disabled=true i],",
    "[aria-readonly=true i],[data-private],[data-sensitive],[data-secret],[data-mask],",
    "[data-1p-ignore],[data-lpignore],[data-dd-privacy],[data-fs-exclude],[data-hj-suppress],",
    "input:is([type=password i],[type=file i],[type=hidden i]),label[for],",
    ":is(form,fieldset,[role=form],label):has(input:is([type=password i],[type=file i]),",
    "[autocomplete*=password i],[autocomplete*=one-time-code i],[autocomplete*=cc- i],",
    "[autocomplete~=webauthn i],[autocomplete~=username i],",
    "[data-private],[data-sensitive],[data-secret])"
);
type NodeId = i64;

fn id(v: &Value) -> Result<NodeId, ()> {
    v.as_i64().filter(|n| *n > 0).ok_or(())
}

async fn query(page: &Page, node: NodeId, selector: &str) -> Result<Vec<NodeId>, ()> {
    let result = page.call("DOM.querySelectorAll", json!({"nodeId":node,"selector":selector})).await?;
    result["nodeIds"].as_array().filter(|ids| ids.len() <= 16_384).ok_or(())?
        .iter().map(id).collect()
}

#[derive(Clone, Copy, PartialEq)]
struct Rect {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Rect {
    fn quad(quad: &Value) -> Result<Self, ()> {
        let values = quad.as_array().filter(|v| v.len() == 8).ok_or(())?;
        let mut p = [0.; 8];
        for (v, n) in values.iter().zip(p.iter_mut()) {
            *n = v.as_f64().filter(|v| v.is_finite() && v.abs() <= 10_000_000.).ok_or(())?;
        }
        // Do not turn a transformed, reversed or degenerate polygon into a
        // larger clickable rectangle.
        if p[0] != p[6] || p[2] != p[4] || p[1] != p[3] || p[5] != p[7]
            || p[0] >= p[2] || p[1] >= p[5]
        {
            return Err(());
        }
        Ok(Self { left: p[0], top: p[1], right: p[2], bottom: p[5] })
    }

    fn clip(&mut self, other: Self, x: bool, y: bool) -> Result<(), ()> {
        if x {
            self.left = self.left.max(other.left);
            self.right = self.right.min(other.right);
        }
        if y {
            self.top = self.top.max(other.top);
            self.bottom = self.bottom.min(other.bottom);
        }
        (self.left < self.right && self.top < self.bottom).then_some(()).ok_or(())
    }

    fn center(self, visible: Self) -> Result<(i32, i32), ()> {
        let x = ((self.left + self.right) / 2.).round();
        let y = ((self.top + self.bottom) / 2.).round();
        (x > visible.left && x < visible.right && y > visible.top && y < visible.bottom)
            .then_some((x as i32, y as i32)).ok_or(())
    }

    fn normalized(self, view: Self) -> Value {
        json!({"x":self.left/view.right, "y":self.top/view.bottom,
            "width":(self.right-self.left)/view.right, "height":(self.bottom-self.top)/view.bottom})
    }
}

#[derive(PartialEq)]
struct Viewport {
    bounds: Rect,
    metrics: Value,
}

async fn viewport(page: &Page) -> Result<Viewport, ()> {
    let result = page.call("Page.getLayoutMetrics", json!({})).await?;
    let layout = &result["cssLayoutViewport"];
    let visual = &result["cssVisualViewport"];
    let dimension = |key: &str| layout[key].as_f64().filter(|v| (1.0..=32_768.).contains(v)).ok_or(());
    let bounds = Rect { left: 0., top: 0., right: dimension("clientWidth")?, bottom: dimension("clientHeight")? };
    // The location APIs use CSS pixels in the main frame's viewport. Refuse
    // pinch-zoom or mismatched origins instead of guessing a conversion.
    if visual["scale"].as_f64() != Some(1.) || visual["offsetX"].as_f64() != Some(0.)
        || visual["offsetY"].as_f64() != Some(0.)
    {
        return Err(());
    }
    for key in ["clientWidth", "clientHeight", "pageX", "pageY"] {
        let delta = layout[key].as_f64().ok_or(())? - visual[key].as_f64().ok_or(())?;
        if !delta.is_finite() || delta.abs() > 1. { return Err(()); }
    }
    Ok(Viewport { bounds, metrics: json!([layout,visual]) })
}

async fn hit(page: &Page, x: i32, y: i32) -> Result<(NodeId, i64), ()> {
    let report = page.call("DOM.getNodeForLocation", json!({
        "x":x,"y":y,"includeUserAgentShadowDOM":false,"ignorePointerEventsNone":false
    })).await?;
    let backend = id(&report["backendNodeId"])?;
    let node = if let Ok(front) = id(&report["nodeId"]) {
        front
    } else {
        let nodes = page.call("DOM.pushNodesByBackendIdsToFrontend",
            json!({"backendNodeIds":[backend]})).await?;
        let [front] = nodes["nodeIds"].as_array().ok_or(())?.as_slice() else { return Err(()) };
        id(front)?
    };
    Ok((node, backend))
}

fn clean(raw: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    let mut length = 0;
    for c in raw.chars() {
        if c.is_whitespace() || c.is_control() || matches!(c, '\u{061c}' | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
        {
            space = !out.is_empty();
            continue;
        }
        length += c.len_utf16() + usize::from(space);
        if length > 600 { break; }
        if space { out.push(' '); }
        space = false;
        out.push(c);
    }
    out
}

fn private_hint(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    let compact: String = lower.chars().filter(char::is_ascii_alphanumeric).collect();
    ["password","passwd","passcode","passkey","passphrase","credential","secret","private","sensitive",
        "username","webauthn","currentpwd","newpwd","securitypin","securityanswer","authcode","csrf",
        "securitycode","verificationcode","onetime","creditcard","cardnumber","ccnumber","cvv",
        "cvc","ccnum","authtoken","accesstoken","apikey","recoverycode","routingnumber",
        "bankaccount","socialsecurity","twofactor","multifactor"].iter().any(|s| compact.contains(*s))
        || lower.split(|c: char| !c.is_ascii_alphanumeric())
            .any(|s| matches!(s, "otp" | "pin" | "pwd" | "token" | "ssn" | "mfa" | "2fa" | "masked"))
}

struct Node {
    backend: i64,
    tag: String,
    signature: [u8; 32],
    layout: [u8; 32],
    border: Rect,
    clip: Option<(Rect, bool, bool)>,
    editable: bool,
    clickable: bool,
    text_allowed: bool,
}

pub(super) fn attributes(node: &Value) -> Result<BTreeMap<&str, &str>, ()> {
    let attrs = node["attributes"].as_array().filter(|v| v.len() <= 256 && v.len() % 2 == 0).ok_or(())?;
    let mut map = BTreeMap::new();
    for pair in attrs.chunks_exact(2) {
        let (key, value) = (pair[0].as_str().ok_or(())?, pair[1].as_str().ok_or(())?);
        if key.is_empty() || map.insert(key, value).is_some() || private_hint(key)
            || matches!(key, "hidden" | "inert" | "readonly" | "disabled" | "contenteditable" | "data-mask"
                | "data-1p-ignore" | "data-lpignore" | "data-dd-privacy" | "data-fs-exclude" | "data-hj-suppress")
            || matches!(key, "aria-hidden" | "aria-disabled" | "aria-readonly") && value.eq_ignore_ascii_case("true")
            || key == "autocomplete" && !matches!(value.to_ascii_lowercase().as_str(),
                "" | "off" | "on" | "email" | "url" | "tel" | "name" | "given-name" | "family-name")
            || (matches!(key, "id" | "name" | "class" | "placeholder" | "title" | "for" |
                "autocomplete" | "aria-label" | "aria-labelledby" | "aria-describedby" | "data-testid")
                && private_hint(value))
        {
            return Err(());
        }
    }
    Ok(map)
}

async fn describe(page: &Page, node: NodeId, depth: u8) -> Result<Value, ()> {
    let mut result = page.call("DOM.describeNode", json!({"nodeId":node,"depth":depth,"pierce":false})).await?;
    let node = result.get_mut("node").ok_or(())?.take();
    if node["nodeType"] != 1 || node.get("contentDocument").is_some()
        || node.get("frameId").is_some() || node.get("pseudoType").is_some()
        || node.get("shadowRootType").is_some()
        || node["shadowRoots"].as_array().is_some_and(|roots|
            roots.iter().any(|root| root["shadowRootType"] != "user-agent"))
    {
        return Err(());
    }
    Ok(node)
}

fn signature(node: &Value) -> [u8; 32] {
    // Attribute values (including href and any default field value) never
    // become annotation fields, selectors, error messages or cached strings.
    Sha256::digest(json!([node["backendNodeId"],node["localName"],node["attributes"]]).to_string()).into()
}

async fn model(page: &Page, node: NodeId) -> Result<Value, ()> {
    let mut report = page.call("DOM.getBoxModel", json!({"nodeId":node})).await?;
    Ok(report.get_mut("model").ok_or(())?.take())
}

impl Node {
    async fn load(page: &Page, front: NodeId, base: &url::Url) -> Result<Self, ()> {
        let node = describe(page, front, 0).await?;
        let backend = id(&node["backendNodeId"])?;
        let tag = node["localName"].as_str().ok_or(())?;
        if tag.len() > 32 || !tag.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
            || !tag.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
            || node["nodeName"] != tag.to_ascii_uppercase()
            || matches!(tag, "iframe" | "frame" | "object" | "embed" | "select" | "option" |
                "template" | "script" | "noscript" | "style" | "output")
        {
            return Err(());
        }
        let attrs = attributes(&node)?;
        let attr = |name: &str| attrs.get(name).copied().unwrap_or("");
        let role = attr("role").to_ascii_lowercase();
        let field = matches!(tag, "input" | "textarea");
        let kind = attr("type").to_ascii_lowercase();
        let editable = tag == "textarea" || tag == "input"
            && matches!(kind.as_str(), "" | "text" | "search" | "email" | "url" | "tel");
        if field && !editable || matches!(role.as_str(), "textbox" | "combobox") {
            return Err(());
        }
        // Labels can forward a click to a different control. Anchors are
        // actionable only with a validated HTTP(S) destination in this view.
        let clickable = match tag {
            "label" => false,
            "a" => !attr("href").is_empty() && !attrs.contains_key("download")
                && matches!(attr("target"), "" | "_self")
                && base.join(attr("href")).ok().is_some_and(|u| security::web_url(u.as_str(), 4096).is_some()),
            "button" | "summary" => true,
            _ => editable || role == "button",
        };

        let style = page.call("CSS.getComputedStyleForNode", json!({"nodeId":front})).await?;
        let styles = style["computedStyle"].as_array().ok_or(())?;
        let get = |name: &str| styles.iter().find(|s| s["name"] == name)
            .and_then(|s| s["value"].as_str()).ok_or(());
        if matches!(get("display")?, "none" | "contents") || get("visibility")? != "visible"
            || get("pointer-events")? == "none" || get("content-visibility")? == "hidden"
            || !matches!(get("opacity")?.parse::<f64>(), Ok(opacity) if (0.05..=1.).contains(&opacity))
            || get("clip")? != "auto" || get("clip-path")? != "none" || get("mask-image")? != "none"
            || get("filter")? != "none" || get("-webkit-text-security")? != "none"
        {
            return Err(());
        }
        let layout = model(page, front).await?;
        let border = Rect::quad(&layout["border"])?;
        let (x, y) = (get("overflow-x")? != "visible", get("overflow-y")? != "visible");
        let clip = if x || y { Some((Rect::quad(&layout["padding"])?, x, y)) } else { None };
        let text_allowed = !field && node["childNodeCount"].as_u64() == Some(1)
            && get("font-size")? != "0px" && get("text-indent")? == "0px"
            && get("-webkit-text-fill-color")?.starts_with("rgb(")
            && !matches!(role.as_str(), "searchbox" | "spinbutton" | "listbox");
        Ok(Self {
            backend, tag: tag.to_owned(), signature: signature(&node), border, clip,
            layout: Sha256::digest(json!([layout,x,y]).to_string()).into(),
            editable, clickable, text_allowed,
        })
    }

    // Accept only a single direct, rendered text node. There is deliberately
    // no fallback to textContent, form values, placeholders or accessible names.
    async fn visible_text(&self, page: &Page, front: NodeId, visible: Rect) -> Result<String, ()> {
        if !self.text_allowed { return Ok(String::new()); }
        let node = describe(page, front, 1).await?;
        if signature(&node) != self.signature { return Err(()); }
        let Some([text]) = node["children"].as_array().map(Vec::as_slice) else {
            return Ok(String::new());
        };
        if text["nodeType"] != 3 { return Ok(String::new()); }
        let backend = id(&text["backendNodeId"])?;
        let raw = text["nodeValue"].as_str().ok_or(())?;
        if raw.len() > 4000 || private_hint(raw) { return Err(()); }
        let Ok(report) = page.call("DOM.getContentQuads", json!({"backendNodeId":backend})).await else {
            return Ok(String::new());
        };
        let Some(lines) = report["quads"].as_array().filter(|q| (1..=4).contains(&q.len())) else {
            return Ok(String::new());
        };
        for line in lines {
            let Ok(rect) = Rect::quad(line) else { return Ok(String::new()) };
            if rect.left < visible.left || rect.top < visible.top
                || rect.right > visible.right || rect.bottom > visible.bottom
            {
                return Ok(String::new());
            }
            let Ok((x, y)) = rect.center(rect) else { return Ok(String::new()) };
            for col in [(rect.left + 1.).floor() as i32, x, (rect.right - 1.).ceil() as i32] {
                if hit(page, col, y).await? != (front, self.backend) {
                    return Ok(String::new());
                }
            }
        }
        Ok(clean(raw))
    }
}

// Query top-document elements only. Document order lets us descend through
// direct-child lists without asking CDP to return a full DOM with field data.
// Every constructed path is also required to resolve uniquely to the hit.
struct Scan<'a> {
    page: &'a Page,
    viewport: Viewport,
    root: NodeId,
    html: NodeId,
    document: [u8; 32],
    base: url::Url,
    order: BTreeMap<NodeId, usize>,
    blocked: BTreeSet<NodeId>,
    nodes: BTreeMap<NodeId, Node>,
    children: BTreeMap<(NodeId, String), Vec<NodeId>>,
}

impl<'a> Scan<'a> {
    async fn open(page: &'a Page) -> Result<Self, ()> {
        page.call("DOM.enable", json!({})).await?;
        page.call("CSS.enable", json!({})).await?;
        let doc = page.call("DOM.getDocument", json!({"depth":0,"pierce":false})).await?;
        let node = &doc["root"];
        if node["nodeType"] != 9 { return Err(()); }
        let root = id(&node["nodeId"])?;
        let backend = id(&node["backendNodeId"])?;
        let base = security::web_url(node["baseURL"].as_str().ok_or(())?, 4096).ok_or(())?;
        let document = Sha256::digest(json!([backend,node["documentURL"],node["baseURL"]]).to_string()).into();
        let viewport = viewport(page).await?;
        let all = query(page, root, "*").await?;
        let order: BTreeMap<_, _> = all.iter().enumerate().map(|(i, n)| (*n, i)).collect();
        let html = *all.first().ok_or(())?;
        if order.len() != all.len() || query(page, root, "html").await? != [html] { return Err(()); }
        let blocked = query(page, root, BLOCKED).await?.into_iter().collect();
        Ok(Self {
            page, viewport, root, html, document, base, order, blocked,
            nodes: BTreeMap::new(), children: BTreeMap::new(),
        })
    }

    async fn children(&mut self, parent: NodeId, tag: &str) -> Result<&[NodeId], ()> {
        let key = (parent, tag.to_owned());
        if !self.children.contains_key(&key) {
            let nodes = query(self.page, parent, &format!(":scope > {tag}")).await?;
            self.children.insert(key.clone(), nodes);
        }
        Ok(self.children.get(&key).ok_or(())?.as_slice())
    }

    async fn path(&mut self, target: NodeId) -> Result<(String, Vec<NodeId>), ()> {
        let pos = *self.order.get(&target).ok_or(())?;
        let mut selector = String::from("html");
        let mut path = Vec::new();
        let mut front = self.html;
        for depth in 0..=15 {
            if self.blocked.contains(&front) { return Err(()); }
            if !self.nodes.contains_key(&front) {
                let node = Node::load(self.page, front, &self.base).await?;
                self.nodes.insert(front, node);
            }
            let tag = self.nodes.get(&front).ok_or(())?.tag.clone();
            if depth == 1 && tag != "body" { return Err(()); }
            if let Some(&parent) = path.last() {
                let siblings = self.children(parent, &tag).await?;
                let index = siblings.iter().position(|n| *n == front).ok_or(())? + 1;
                selector.push_str(&format!(" > {tag}:nth-of-type({index})"));
                if selector.len() > 1024 { return Err(()); }
            }
            path.push(front);
            if front == target {
                // Check every prefix in a single query. Moving a node between
                // containers must not leave an old ancestor's policy in force.
                let chain = selector.match_indices(" > ").map(|(i, _)| &selector[..i])
                    .chain(std::iter::once(selector.as_str())).collect::<Vec<_>>().join(",");
                if depth < 2 || query(self.page, self.root, &chain).await? != path { return Err(()); }
                return Ok((selector, path));
            }
            let children = self.children(front, "*").await?.to_vec();
            let mut next = None;
            let mut previous = *self.order.get(&front).ok_or(())?;
            for child in children.into_iter().take(1001) {
                let index = *self.order.get(&child).ok_or(())?;
                if index <= previous { return Err(()); }
                if index > pos { break; }
                next = Some(child);
                previous = index;
            }
            front = next.ok_or(())?;
        }
        Err(())
    }

    async fn capture(&mut self, front: NodeId, required: Option<NodeId>) -> Result<Target, ()> {
        let (selector, path) = self.path(front).await?;
        if required.is_some_and(|n| !path.contains(&n)) { return Err(()); }
        let node = self.nodes.get(&front).ok_or(())?;
        let mut bounds = self.viewport.bounds;
        let mut evidence = Sha256::new();
        evidence.update(self.document);
        evidence.update(self.viewport.metrics.to_string().as_bytes());
        let mut clickable = false;
        let mut forwarded = false;
        for &n in &path {
            let part = self.nodes.get(&n).ok_or(())?;
            evidence.update(part.signature);
            evidence.update(part.layout);
            if n != front {
                if part.editable { return Err(()); }
                if let Some((clip, x, y)) = part.clip { bounds.clip(clip, x, y)?; }
            }
            if part.clickable {
                if clickable { return Err(()); }
                clickable = true;
            }
            if part.tag == "label" || part.tag == "a" && !part.clickable { forwarded = true; }
        }
        let mut visible = node.border;
        visible.clip(bounds, true, true)?;
        let (x, y) = node.border.center(visible)?;
        let mut content = visible;
        if let Some((clip, x, y)) = node.clip { content.clip(clip, x, y)?; }
        let text = node.visible_text(self.page, front, content).await?;
        if hit(self.page, x, y).await? != (front, node.backend) { return Err(()); }
        // The site title is separately reviewed by browser_status. Do not
        // substitute any aria, placeholder, title or value attribute here.
        let value = json!({"selector":selector,"tag":node.tag,"title":"","text":text,
            "rect":visible.normalized(self.viewport.bounds)});
        Ok(Target {
            value, backend: node.backend, x, y, editable: node.editable,
            clickable: clickable && !forwarded, fingerprint: evidence.finalize().into(),
        })
    }

    async fn at(&mut self, x: i32, y: i32, required: Option<NodeId>) -> Result<Target, ()> {
        let (front, backend) = hit(self.page, x, y).await?;
        let target = self.capture(front, required).await?;
        if target.backend != backend { return Err(()); }
        Ok(target)
    }

    async fn finish(&self) -> Result<(), ()> {
        let blocked: BTreeSet<_> = query(self.page, self.root, BLOCKED).await?.into_iter().collect();
        if blocked != self.blocked || viewport(self.page).await? != self.viewport { return Err(()); }
        Ok(())
    }
}

pub(super) async fn read(page: &Page, point: Option<(f64, f64)>) -> Result<Vec<Target>, ()> {
    if point.is_some_and(|(x, y)| !(0.0..1.0).contains(&x) || !(0.0..1.0).contains(&y)) {
        return Err(());
    }
    let mut scan = Scan::open(page).await?;
    let view = scan.viewport.bounds;
    let mut targets = Vec::new();
    if let Some((x, y)) = point {
        let (x, y) = ((x * view.right).floor() as i32, (y * view.bottom).floor() as i32);
        targets.push(scan.at(x, y, None).await?);
    } else {
        let mut seen = BTreeSet::new();
        for candidate in query(page, scan.root, CANDIDATES).await?.into_iter().take(250) {
            if targets.len() == 40 { break; }
            if scan.blocked.contains(&candidate) { continue; }
            let Ok(layout) = model(page, candidate).await else { continue };
            let Ok(mut rect) = Rect::quad(&layout["border"]) else { continue };
            if rect.clip(view, true, true).is_err() { continue; }
            let Ok((x, y)) = rect.center(rect) else { continue };
            // The center of a button may be a child span. Accept only that
            // exact descendant, never an unrelated overlay at the same point.
            let Ok(target) = scan.at(x, y, Some(candidate)).await else { continue };
            if seen.insert(target.backend) { targets.push(target); }
        }
    }
    scan.finish().await?;
    Ok(targets)
}

pub(super) async fn focused(page: &Page) -> Result<Target, ()> {
    let mut scan = Scan::open(page).await?;
    let focused = query(page, scan.root, ":focus").await?;
    let [front] = focused.as_slice() else { return Err(()) };
    let target = scan.capture(*front, None).await?;
    scan.finish().await?;
    if !target.clickable && !target.editable || query(page, scan.root, ":focus").await? != focused {
        return Err(());
    }
    Ok(target)
}

pub(super) async fn resolve(page: &Page, target: &Target) -> Result<(), ()> {
    // Rebuild from the hit rather than accepting a selector from request data.
    // Frontend ids can change across getDocument calls. Backend identities of
    // the document and every ancestor must still match the reviewed path.
    let mut scan = Scan::open(page).await?;
    let (front, backend) = hit(page, target.x, target.y).await?;
    if backend != target.backend || scan.capture(front, None).await? != *target { return Err(()); }
    scan.finish().await?;
    // A clickable parent can own the href, form action or disabled state
    // even when the hit itself is only a text span.
    let (_, path) = scan.path(front).await?;
    for node in path {
        let current = describe(page, node, 0).await?;
        if signature(&current) != scan.nodes.get(&node).ok_or(())?.signature { return Err(()); }
    }
    if hit(page, target.x, target.y).await? != (front, backend) {
        return Err(());
    }
    Ok(())
}
