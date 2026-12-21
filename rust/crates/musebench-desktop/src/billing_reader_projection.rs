//! Native DOM/AX field projection. No page text, HTML, script projection or
//! unrelated-frame contents are retrieved. Search returns opaque IDs only;
//! membership in the selected main/body is established before any AX read.
use super::*;
use std::{
    cell::Cell,
    collections::{BTreeMap, BTreeSet},
};

// A preorder successor can belong to another parent. Only labels which
// actually have an adjacent element may use the first ID after their subtree.
const WITH_SIBLING: &str = "*:has(+ *)";
const LABELS: [&str; 10] = [
    "Current balance",
    "Free credits in use",
    "Your balance reaches",
    "Month-to-date spend",
    "Spend this month",
    "Total spend this month",
    "Monthly spend limit alert",
    "Monthly spend alert",
    "Set a monthly amount to get email alerts as you approach it.",
    "Set up",
];
const MAX_SCOPE_NODES: usize = 4096;
const MAX_MATCHES: usize = 128;
const BLOCKED_FIELDS: &str =
    "input,textarea,select,iframe,frame,script,style,object,embed,[contenteditable]";

struct Document<'a> {
    read: &'a Read,
    session: Option<String>,
    root: u64,
    ordered: Vec<u64>,
    with_sibling: BTreeSet<u64>,
    order: BTreeMap<u64, usize>,
    blocked: BTreeSet<u64>,
    stable: Rc<Cell<bool>>,
    watches: Vec<(ICoreWebView2DevToolsProtocolEventReceiver, i64)>,
}

fn ids(value: &Value, key: &str, limit: usize) -> Option<Vec<u64>> {
    let values = value[key].as_array().filter(|v| v.len() <= limit)?;
    let mut seen = BTreeSet::new();
    values
        .iter()
        .map(|v| {
            let id = v.as_u64().filter(|n| *n > 0)?;
            seen.insert(id).then_some(id)
        })
        .collect()
}
fn next_element(
    order: &[u64], has_sibling: &BTreeSet<u64>, position: usize, descendants: &[u64],
) -> Option<u64> {
    if !has_sibling.contains(order.get(position)?) { return None; }
    let start = position.checked_add(1)?;
    let next = start.checked_add(descendants.len())?;
    if order.get(start..next)? != descendants { return None; }
    order.get(next).copied()
}

fn normalized(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}
fn ax_text(value: &Value, limit: usize) -> Option<String> {
    let nodes = value["nodes"].as_array().filter(|v| v.len() <= 16)?;
    let mut text = Vec::new();
    let mut seen = BTreeSet::new();
    for node in nodes {
        if node["ignored"].as_bool()? {
            continue;
        }
        if node["role"]["value"] != "StaticText" {
            return None;
        }
        if !seen.insert(node["nodeId"].as_str()?) {
            return None;
        }
        let value = node["name"]["value"].as_str()?;
        if value.encode_utf16().count() > limit {
            return None;
        }
        let value = normalized(value);
        if !value.is_empty() {
            text.push(value);
        }
    }
    let value = text.join(" ");
    (!value.is_empty() && value.encode_utf16().count() <= limit).then_some(value)
}
fn field_text(label: usize, text: &str) -> Option<String> {
    if label >= 8 {
        return None;
    }
    let text = normalized(text);
    (text.encode_utf16().count() <= 64
        && parse_billing_text(&format!("Current balance\n{text}")).is_some())
    .then_some(text)
}
fn label_query(label: &str) -> String {
    // All XPath input is this closed ASCII label table, never a site/account/user
    // string. The outermost element with exactly the label handles nested spans
    // without mistaking their wrapper for the following amount.
    let same = format!("translate(normalize-space(.),'ABCDEFGHIJKLMNOPQRSTUVWXYZ','abcdefghijklmnopqrstuvwxyz')='{}'", label.to_ascii_lowercase());
    format!("//*[{same} and not(parent::*[{same}])]")
}

impl Read {
    // Cleanup is allowed after revocation/deadline, but only discards native
    // handles owned by this read. No result/body is requested or consumed.
    fn discard(&self, session: Option<&str>, method: &'static str, params: Value) {
        discard_handle(&self.web, session, method, params);
    }

    // The callback owns the WebView and session name until delivery. The
    // received guard owns the search ID even if this read is revoked while
    // the callback is pending or the receiver has already been dropped.
    async fn acquire_search(&self, session: Option<&str>, query: String) -> Option<(SearchResults, Value)> {
        if !self.valid() { return None; }
        let (tx, rx) = async_channel::bounded(1);
        let web = self.web.clone();
        let owned_session = session.map(str::to_owned);
        let completion = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(move |hr, raw| {
            let result = if hr.is_ok() && raw.len() <= 128 * 1024 {
                serde_json::from_str::<Value>(&raw).ok().and_then(|value| {
                    let id = search_id(&value)?.to_owned();
                    let guard = SearchResults { web: web.clone(), session: owned_session.clone(), id };
                    Some((guard, value))
                })
            } else { None };
            let _ = tx.try_send(result);
            Ok(())
        }));
        unsafe {
            let method = HSTRING::from("DOM.performSearch");
            let params = HSTRING::from(json!({"query":query,"includeUserAgentShadowDOM":false}).to_string());
            if let Some(session) = session {
                self.web.cast::<ICoreWebView2_11>().ok()?
                    .CallDevToolsProtocolMethodForSession(&HSTRING::from(session), &method, &params, &completion).ok()?;
            } else {
                self.web.CallDevToolsProtocolMethod(&method, &params, &completion).ok()?;
            }
        }
        loop {
            if !self.valid() { return None; }
            match rx.try_recv() {
                Ok(Some((guard, value))) if value.get("error").is_none() => return Some((guard, value)),
                Err(async_channel::TryRecvError::Empty) => self.executor.timer(std::time::Duration::from_millis(4)).await,
                _ => return None,
            }
        }
    }
}

// Best effort COM cleanup on the foreground apartment. The WebView and
// arguments remain alive through submission, and COM retains the callback.
// Failure does not authorize using the discarded resource again.
fn discard_handle(web: &ICoreWebView2, session: Option<&str>, method: &'static str, params: Value) {
    debug_assert!(matches!(method, "Target.detachFromTarget" | "DOM.discardSearchResults"));
    let callback = CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(())));
    unsafe {
        let method = HSTRING::from(method);
        let params = HSTRING::from(params.to_string());
        if let Some(session) = session {
            if let Ok(web) = web.cast::<ICoreWebView2_11>() {
                let _ = web.CallDevToolsProtocolMethodForSession(&HSTRING::from(session), &method, &params, &callback);
            }
        } else {
            let _ = web.CallDevToolsProtocolMethod(&method, &params, &callback);
        }
    }
}
fn search_id(value: &Value) -> Option<&str> {
    value["searchId"].as_str().filter(|s| !s.is_empty() && s.len() <= 256)
}
struct SearchResults {
    web: ICoreWebView2,
    session: Option<String>,
    id: String,
}
impl Drop for SearchResults {
    fn drop(&mut self) {
        discard_handle(&self.web, self.session.as_deref(), "DOM.discardSearchResults", json!({"searchId":self.id}));
    }
}

impl Document<'_> {
    fn watch_changes(&mut self) -> Option<()> {
        // The ID membership snapshot is read-local. Same-document edits or
        // reparenting revoke it before a later field response can be accepted.
        // Do not obtain ParameterObjectAsJson: event contents (including
        // unrelated documents' new nodes/attribute values) are never read.
        for name in [
            "DOM.documentUpdated",
            "DOM.childNodeInserted",
            "DOM.childNodeRemoved",
            "DOM.characterDataModified",
            "DOM.attributeModified",
            "DOM.attributeRemoved",
        ] {
            let stable = self.stable.clone();
            unsafe {
                let receiver = self
                    .read
                    .web
                    .GetDevToolsProtocolEventReceiver(&HSTRING::from(name))
                    .ok()?;
                let mut token = 0;
                receiver
                    .add_DevToolsProtocolEventReceived(
                        &DevToolsProtocolEventReceivedEventHandler::create(Box::new(
                            move |_, _| {
                                stable.set(false);
                                Ok(())
                            },
                        )),
                        &mut token,
                    )
                    .ok()?;
                self.watches.push((receiver, token));
            }
        }
        Some(())
    }
    async fn call(&self, method: &'static str, params: Value) -> Option<Value> {
        if !self.stable.get() {
            return None;
        }
        let value = self
            .read
            .call_in(self.session.as_deref(), method, params)
            .await?;
        self.stable.get().then_some(value)
    }
    async fn nodes(&self, root: u64, selector: &str, limit: usize) -> Option<Vec<u64>> {
        ids(
            &self
                .call(
                    "DOM.querySelectorAll",
                    json!({"nodeId":root,"selector":selector}),
                )
                .await?,
            "nodeIds",
            limit,
        )
    }
    async fn search(&self, label: &str) -> Option<Vec<u64>> {
        if !self.stable.get() { return None; }
        let (search, result) = self.read.acquire_search(self.session.as_deref(), label_query(label)).await?;
        if !self.stable.get() { return None; }
        let id = search.id.as_str();
        let count = result["resultCount"].as_u64()?;
        let matches = if count > MAX_MATCHES as u64 {
            None
        } else if count == 0 {
            Some(vec![])
        } else {
            self.call(
                "DOM.getSearchResults",
                json!({"searchId":id,"fromIndex":0,"toIndex":count}),
            )
            .await
            .and_then(|v| ids(&v, "nodeIds", MAX_MATCHES))
            .filter(|v| v.len() == count as usize)
        };
        drop(search);
        // Search can enumerate opaque IDs in descendant documents. CSS scope
        // membership excludes every other frame BEFORE text/attributes/AX read.
        Some(
            matches?
                .into_iter()
                .filter(|n| self.order.contains_key(n) && !self.blocked.contains(n))
                .collect(),
        )
    }
    async fn text(&self, node: u64, limit: usize) -> Option<String> {
        if !self.order.contains_key(&node) || self.blocked.contains(&node) {
            return None;
        }
        if !self
            .nodes(node, BLOCKED_FIELDS, MAX_SCOPE_NODES)
            .await?
            .is_empty()
        {
            return None;
        }
        let box_model = self.call("DOM.getBoxModel", json!({"nodeId":node})).await?;
        if box_model["model"]["width"].as_f64()? <= 0.
            || box_model["model"]["height"].as_f64()? <= 0.
        {
            return None;
        }
        // Only this single reviewed label/value element's visible text nodes.
        // Never request ancestors, siblings, full AX tree or main/body content.
        ax_text(
            &self
                .call(
                    "Accessibility.queryAXTree",
                    json!({"nodeId":node,"role":"StaticText"}),
                )
                .await?,
            limit,
        )
    }
    async fn adjacent(&self, node: u64) -> Option<u64> {
        if !self.order.contains_key(&node) || self.blocked.contains(&node) {
            return None;
        }
        let descendants = self.nodes(node, "*", MAX_SCOPE_NODES).await?;
        let id = next_element(&self.ordered, &self.with_sibling, self.order[&node], &descendants)?;
        // An absent/foreign/root/control element is unavailable, never fallback.
        (self.order.get(&id)? > self.order.get(&node)? && !self.blocked.contains(&id)).then_some(id)
    }
    async fn rows(&self) -> Option<String> {
        let mut fields = Vec::new();
        let mut seen = BTreeSet::new();
        for (kind, label) in LABELS.iter().enumerate() {
            for node in self.search(label).await? {
                if !seen.insert(node) {
                    return None;
                }
                // AX removes CSS/aria-hidden content. Never accept a search
                // match whose actual visible scoped label differs.
                let Some(text) = self.text(node, 128).await else {
                    continue;
                };
                if !text.eq_ignore_ascii_case(label) {
                    continue;
                }
                let value = if kind < 8 {
                    match self.adjacent(node).await {
                        Some(next) => self
                            .text(next, 64)
                            .await
                            .and_then(|s| field_text(kind, &s))
                            .unwrap_or_else(|| "-".into()),
                        None => "-".into(),
                    }
                } else {
                    String::new()
                };
                fields.push((self.order[&node], kind, value));
                if fields.len() > MAX_MATCHES {
                    return None;
                }
            }
        }
        fields.sort_by_key(|row| row.0);
        let text = fields
            .into_iter()
            .flat_map(|(_, kind, value)| {
                if kind < 8 {
                    vec![LABELS[kind].to_owned(), value]
                } else {
                    vec![LABELS[kind].to_owned()]
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
        // A failed last field lookup may mean the DOM changed during its await.
        // Never return a partial projection after the membership snapshot was revoked.
        (self.stable.get() && text.len() <= 8192).then_some(text)
    }
}
impl Drop for Document<'_> {
    fn drop(&mut self) {
        self.stable.set(false);
        // The read owns these receivers and tokens on the foreground apartment.
        // Removal can fail after navigation. Late callbacks only set this
        // read's revoked flag, and Drop cannot report a COM failure.
        for (receiver, token) in self.watches.drain(..) {
            unsafe {
                let _ = receiver.remove_DevToolsProtocolEventReceived(token);
            }
        }
        if let Some(session) = &self.session {
            self.read.discard(
                None,
                "Target.detachFromTarget",
                json!({"sessionId":session}),
            );
        }
    }
}

pub(super) async fn project(read: &Read, frame: &Frame, embedded: bool) -> Option<String> {
    let mut document = Document {
        read,
        session: None,
        root: 0,
        ordered: Vec::new(),
        with_sibling: BTreeSet::new(),
        order: BTreeMap::new(),
        blocked: BTreeSet::new(),
        stable: Rc::new(Cell::new(true)),
        watches: Vec::new(),
    };
    let root = read
        .call("DOM.getDocument", json!({"depth":0,"pierce":false}))
        .await?;
    let mut root = root["root"].clone();
    if embedded {
        let owner = read
            .call("DOM.getFrameOwner", json!({"frameId":frame.id}))
            .await?;
        let owner = read
            .call(
                "DOM.describeNode",
                json!({"backendNodeId":owner["backendNodeId"].as_u64()?,"depth":0,"pierce":false}),
            )
            .await?;
        if owner["node"]["contentDocument"].is_object() {
            let content = &owner["node"]["contentDocument"];
            if content["documentURL"].as_str()? != frame.url {
                return None;
            }
            let backend = content["backendNodeId"].as_u64()?;
            let pushed = read
                .call(
                    "DOM.pushNodesByBackendIdsToFrontend",
                    json!({"backendNodeIds":[backend]}),
                )
                .await?;
            root = content.clone();
            root["nodeId"] = json!(ids(&pushed, "nodeIds", 1)?.into_iter().next()?);
        } else {
            // Out-of-process iframe: attach ONLY the already-proven matching
            // frame ID, not a global auto-attach/all-targets session.
            let info = read
                .call("Target.getTargetInfo", json!({"targetId":frame.id}))
                .await?;
            if info["targetInfo"]["type"] != "iframe"
                || info["targetInfo"]["url"].as_str()? != frame.url
            {
                return None;
            }
            let attached = read
                .call(
                    "Target.attachToTarget",
                    json!({"targetId":frame.id,"flatten":true}),
                )
                .await?;
            document.session = Some(
                attached["sessionId"]
                    .as_str()
                    .filter(|s| !s.is_empty() && s.len() <= 256)?
                    .to_owned(),
            );
            let tree = document.call("Page.getFrameTree", json!({})).await?;
            let current = &tree["frameTree"]["frame"];
            if current["id"] != frame.id
                || current["loaderId"] != frame.loader
                || current["url"].as_str()? != frame.url
            {
                return None;
            }
            root = document
                .call("DOM.getDocument", json!({"depth":0,"pierce":false}))
                .await?["root"]
                .clone();
        }
    }
    if root["documentURL"].as_str()? != frame.url || root["nodeType"] != 9 {
        return None;
    }
    let root_id = root["nodeId"].as_u64().filter(|n| *n > 0)?;
    let selector = if embedded { "body" } else { "main" };
    let scope = document.nodes(root_id, selector, 2).await?;
    if scope.len() != 1 {
        return None;
    }
    document.root = scope[0];
    document.watch_changes()?;
    document.ordered = document.nodes(document.root, "*", MAX_SCOPE_NODES).await?;
    document.order = document.ordered.iter().copied()
        .enumerate()
        .map(|(i, n)| (n, i))
        .collect();
    document.blocked = document
        .nodes(document.root, BLOCKED_FIELDS, MAX_SCOPE_NODES)
        .await?
        .into_iter()
        .collect();
    document.with_sibling = document.nodes(document.root, WITH_SIBLING, MAX_SCOPE_NODES)
        .await?.into_iter().collect();
    if !document.with_sibling.iter().all(|id| document.order.contains_key(id)) { return None; }
    document.rows().await
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn search_id_requires_bounded_nonempty_string() {
        assert_eq!(search_id(&json!({"searchId":"opaque"})), Some("opaque"));
        assert!(search_id(&json!({"searchId":""})).is_none());
        assert!(search_id(&json!({"searchId":42})).is_none());
        assert!(search_id(&json!({"searchId":"x".repeat(257)})).is_none());
    }
    #[::core::prelude::v1::test]
    fn only_scoped_visible_short_numeric_fields_project() {
        let ax = |text: &str| json!({"nodes":[{"nodeId":"1","ignored":false,"role":{"value":"StaticText"},"name":{"value":text}}]});
        assert_eq!(
            field_text(0, &ax_text(&ax("EUR 1,234.56"), 64).unwrap()),
            Some("EUR 1,234.56".into())
        );
        assert!(field_text(0, "private account identifier").is_none());
        assert!(field_text(0, "USD 12,34.00").is_none());
        assert!(field_text(0, "USD 1.00\nCurrent balance\nUSD 9.00").is_none());
        assert!(ax_text(&ax(&"x".repeat(65)), 64).is_none());
        let mut hidden = ax("USD 1.00");
        hidden["nodes"][0]["ignored"] = json!(true);
        assert!(ax_text(&hidden, 64).is_none());
        let mut control = ax("USD 1.00");
        control["nodes"][0]["role"]["value"] = json!("textbox");
        assert!(ax_text(&control, 64).is_none());
        assert!(ids(&json!({"nodeIds":[1,1]}), "nodeIds", 8).is_none());
        assert!(ids(&json!({"nodeIds":[0]}), "nodeIds", 8).is_none());
        assert!(ids(&json!({"nodeIds":[1,2]}), "nodeIds", 1).is_none());
        let order = [1, 2, 3, 4, 5];
        let siblings = BTreeSet::from([1, 2]);
        assert_eq!(next_element(&order, &siblings, 0, &[2, 3, 4]), Some(5));
        assert_eq!(next_element(&order, &siblings, 1, &[]), Some(3));
        assert_eq!(next_element(&order, &siblings, 0, &[3, 2, 4]), None);
        assert_eq!(next_element(&order, &siblings, 3, &[]), None);
    }
}
