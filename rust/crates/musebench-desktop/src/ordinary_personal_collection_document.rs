use super::*;
use serde_json::{json, Value};
use std::{cell::Cell, collections::BTreeMap};
use webview2_com::take_pwstr;
use windows::core::PWSTR;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum GroupKind {
    Chats,
    Ideas,
    Goals,
}
impl GroupKind {
    pub(super) const ALL: [Self; 3] = [Self::Chats, Self::Ideas, Self::Goals];
    pub(super) fn index(self) -> usize {
        self as usize
    }
    pub(super) fn title(self) -> &'static str {
        match self {
            Self::Chats => "Side chats",
            Self::Ideas => "Ideas",
            Self::Goals => "Goals",
        }
    }
    pub(super) fn destination(self) -> PersonalDestination {
        match self {
            Self::Chats => PersonalDestination::Bot,
            Self::Ideas => PersonalDestination::Ideas,
            Self::Goals => PersonalDestination::Goals,
        }
    }
    fn prefix(self) -> &'static str {
        match self {
            Self::Chats => "/thread/",
            Self::Ideas => "/ideas/",
            Self::Goals => "/goals/",
        }
    }
    fn allows_path(self, path: &str) -> bool {
        let path = path.split(['?', '#']).next().unwrap_or_default();
        let section = self.prefix().trim_end_matches('/');
        (self == Self::Chats && path == "/")
            || (self != Self::Chats && path == section)
            || self.item_path(path).is_some()
    }
    pub(super) fn item_path(self, path: &str) -> Option<String> {
        let id = path.strip_prefix(self.prefix())?;
        (!id.is_empty()
            && id.len() <= 160
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
            && !(self == Self::Chats && id == "new"))
            .then(|| path.into())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Target {
    Link(String),
    Title(String),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct CollectionItem {
    pub(super) title: String,
    pub(super) target: Target,
}
#[derive(Clone)]
pub(super) enum Read {
    SignedOut,
    Loading,
    Unavailable,
    Ready(Vec<(CollectionItem, u64)>, Selection, Option<String>),
}
#[derive(Clone)]
pub(super) enum Selection {
    Known(Option<CollectionItem>),
    Unreported,
}
pub(super) fn meta_location<'a>(routes: &Routes, url: &'a str) -> Option<(&'a str, &'a str)> {
    let origin_len = match routes {
        Routes::Official => ["https://www.meta.ai", "https://meta.ai"]
            .iter()
            .find(|origin| {
                url.strip_prefix(**origin)
                    .is_some_and(|p| p.starts_with('/'))
            })?
            .len(),
        #[cfg(test)]
        Routes::Fixture { origin } => {
            url.strip_prefix(origin.as_str())?;
            origin.len()
        }
    };
    let (origin, path) = url.split_at(origin_len);
    (path.starts_with('/') && !path.starts_with("//") && !path.contains('\\') && path.len() <= 8192)
        .then_some((origin, path))
}
pub(super) fn source_url(web: &ICoreWebView2) -> Result<String, ()> {
    let mut raw = PWSTR::null();
    unsafe {
        web.Source(&mut raw).map_err(|_| ())?;
    }
    Ok(take_pwstr(raw))
}
pub(super) fn route_origin(routes: &Routes) -> &str {
    match routes {
        Routes::Official => "https://muse.ai",
        #[cfg(test)]
        Routes::Fixture { origin } => origin,
    }
}
pub(super) fn source_path<'a>(routes: &Routes, url: &'a str) -> Option<&'a str> {
    let path = url.strip_prefix(route_origin(routes))?;
    if !path.starts_with('/') || path.starts_with("//") || path.len() > 8192 || path.contains('\\')
    {
        return None;
    }
    #[cfg(test)]
    if matches!(routes, Routes::Fixture { .. }) && path == "/bot" {
        return Some("/");
    }
    Some(path)
}

#[derive(Clone)]
pub(super) enum Scope {
    Muse(GroupKind),
    MuseSettings(Rc<dyn Fn() -> bool>),
    Timeline(Rc<dyn Fn() -> bool>),
    Meta,
    // An app review/Connect action is authorized for one exact same-document
    // navigation history epoch, unlike routes that intentionally navigate.
    MetaApps { history: u64 },
    RetainedMeta { slot: u64, history: u64 },
}
pub(super) struct Document {
    pub(super) web: ICoreWebView2,
    pub(super) state: Rc<RefCell<TabState>>,
    pub(super) signals: Rc<RefCell<BrowserSignals>>,
    pub(super) routes: Routes,
    pub(super) active: Rc<Cell<bool>>,
    pub(super) deadline: Instant,
    pub(super) executor: BackgroundExecutor,
    pub(super) navigation: u64,
    pub(super) url: String,
    pub(super) scope: Scope,
    pub(super) root_node: Cell<Option<u64>>,
}
impl Document {
    fn muse_group(&self) -> Result<GroupKind, ()> {
        match &self.scope {
            Scope::Muse(g) => Ok(*g),
            Scope::Meta | Scope::MetaApps { .. } | Scope::RetainedMeta { .. }
                | Scope::MuseSettings(_) | Scope::Timeline(_) => Err(()),
        }
    }
    pub(super) fn current(&self) -> Result<(), ()> {
        let s = self.state.borrow();
        let events = self.signals.borrow();
        if !self.active.get()
            || s.navigation != self.navigation
            || !s.committed_site
            || s.closed
            || s.auth
            || s.expired
            || s.failed
            || s.loading
            || events.invalidate.is_some()
            || events.popup.is_some()
            || Instant::now() >= self.deadline
        {
            return Err(());
        }
        let url = source_url(&self.web)?;
        if url != self.url
            || !match &self.scope {
                Scope::Muse(g) => source_path(&self.routes, &url).is_some_and(|p| g.allows_path(p)),
                Scope::MuseSettings(guard) => s.visible && url == PersonalDestination::Bot.target() && guard(),
                Scope::Timeline(guard) => s.visible && guard(),
                Scope::Meta => meta_location(&self.routes, &url).is_some() && s.visible,
                Scope::MetaApps { history } => meta_location(&self.routes, &url).is_some()
                    && s.visible && s.history_epoch == *history
                    && !s.account_boundary && !s.process_failed,
                Scope::RetainedMeta { slot, history } => {
                    !s.visible && s.retained_meta == Some(*slot) && s.history_epoch == *history
                        && meta_location(&self.routes, &url).is_some_and(|(_, p)| meta_document::conversation(p))
                }
            }
        {
            return Err(());
        }
        Ok(())
    }
    pub(super) async fn call(&self, method: &'static str, params: Value) -> Result<Value, ()> {
        // A hidden Meta draft only participates in read-only identity checks.
        if matches!(&self.scope, Scope::RetainedMeta { .. })
            && !matches!(method, "DOM.enable" | "DOM.getDocument" | "DOM.querySelectorAll"
                | "DOM.describeNode" | "DOM.getBoxModel" | "Accessibility.getPartialAXTree")
        {
            return Err(());
        }
        tool_driver::bounded_document_call(&self.web, &self.executor, method, params, || {
            self.current()
        })
        .await
    }
    pub(super) async fn nodes(&self, parent: u64, selector: &str) -> Result<Vec<u64>, ()> {
        self.bounded_nodes(parent, selector, 150).await
    }
    pub(super) async fn bounded_nodes(
        &self,
        parent: u64,
        selector: &str,
        limit: usize,
    ) -> Result<Vec<u64>, ()> {
        let result = self
            .call(
                "DOM.querySelectorAll",
                json!({"nodeId":parent,"selector":selector}),
            )
            .await?;
        let ids = result["nodeIds"].as_array().ok_or(())?;
        if ids.len() > 4096 {
            return Err(());
        }
        ids.iter()
            .take(limit)
            .map(|v| v.as_u64().filter(|n| *n > 0).ok_or(()))
            .collect()
    }
    pub(super) async fn name(&self, node: u64) -> Result<String, ()> {
        let result = self
            .call(
                "Accessibility.getPartialAXTree",
                json!({"nodeId":node,"fetchRelatives":false}),
            )
            .await?;
        let nodes = result["nodes"].as_array().ok_or(())?;
        if nodes.len() != 1 {
            return Err(());
        }
        let text = nodes[0]["name"]["value"].as_str().unwrap_or_default();
        Ok(text
            .split(|c: char| c.is_whitespace() || c.is_ascii_control())
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" "))
    }
    pub(super) async fn attributes(&self, node: u64) -> Result<BTreeMap<String, String>, ()> {
        let result = self
            .call("DOM.getAttributes", json!({"nodeId":node}))
            .await?;
        let attrs = result["attributes"]
            .as_array()
            .filter(|v| v.len() % 2 == 0)
            .ok_or(())?;
        attrs
            .chunks_exact(2)
            .map(|a| {
                Ok((
                    a[0].as_str().ok_or(())?.to_owned(),
                    a[1].as_str().ok_or(())?.to_owned(),
                ))
            })
            .collect()
    }
    pub(super) async fn root(&self) -> Result<u64, ()> {
        self.current()?;
        if let Some(root) = self.root_node.get() {
            return Ok(root);
        }
        self.call("DOM.enable", json!({})).await?;
        let result = self
            .call("DOM.getDocument", json!({"depth":0,"pierce":false}))
            .await?;
        let root = result["root"]["nodeId"]
            .as_u64()
            .filter(|id| *id > 0)
            .ok_or(())?;
        self.root_node.set(Some(root));
        Ok(root)
    }
    pub(super) async fn read(&self) -> Result<Read, ()> {
        let root = self.root().await?;
        if self.nodes(root, "[data-hatch-dock]").await?.len() != 1 {
            let mut signed_out = !self
                .nodes(root, "input[type=password], form[action*=login]")
                .await?
                .is_empty();
            if !signed_out {
                for node in self.nodes(root, "button,[role=button]").await? {
                    let name = self.name(node).await?.to_lowercase();
                    if name == "sign in"
                        || name == "log in"
                        || name.starts_with("log in with ")
                        || ["facebook", "instagram", "meta"]
                            .iter()
                            .any(|p| name.starts_with(&format!("continue with {p}")))
                    {
                        signed_out = true;
                        break;
                    }
                }
            }
            return Ok(if signed_out {
                Read::SignedOut
            } else {
                Read::Unavailable
            });
        }
        let candidates = if self.muse_group()? == GroupKind::Chats {
            let mut groups = self.nodes(root, "nav[aria-label='Side chats']").await?;
            if groups.is_empty()
                && self.state.borrow().visible
                && source_path(&self.routes, &self.url) == Some("/")
            {
                let controls=self.nodes(root,"[data-testid='hatch-chat-switcher-trigger']:not(:disabled):not([aria-disabled=true])").await?;
                if let [trigger] = controls.as_slice() {
                    self.activate_title(*trigger).await?;
                    for _ in 0..10 {
                        groups = self.nodes(root, "nav[aria-label='Side chats']").await?;
                        if !groups.is_empty() {
                            break;
                        }
                        self.executor.timer(Duration::from_millis(80)).await;
                    }
                }
            }
            let [nav] = groups.as_slice() else {
                return Ok(Read::Unavailable);
            };
            if !self.nodes(*nav, "[aria-busy=true]").await?.is_empty() {
                return Ok(Read::Loading);
            }
            for status in self.nodes(*nav, "[role=status],p").await? {
                if self.name(status).await?.to_ascii_lowercase().contains("loading side chats") {
                    return Ok(Read::Loading);
                }
            }
            self.nodes(*nav, "a[href]").await?
        } else {
            let mut scopes = Vec::new();
            for parent in self.nodes(root, "*:has(> header h1)").await? {
                let headings = self.nodes(parent, ":scope > header h1").await?;
                if let [heading] = headings.as_slice() {
                    if self.name(*heading).await? == self.muse_group()?.title() {
                        scopes.push(parent);
                    }
                }
            }
            let [scope] = scopes.as_slice() else {
                return Ok(Read::Unavailable);
            };
            let selector = if self.muse_group()? == GroupKind::Ideas {
                "button[data-pel-click='idea_group_row_click'],a[href]:has(h3)"
            } else {
                "button:has(h3),a[href]:has(h3)"
            };
            let rows = self.nodes(*scope, selector).await?;
            if rows.is_empty() {
                if !self.nodes(*scope, "[aria-busy=true]").await?.is_empty() {
                    return Ok(Read::Loading);
                }
                if self.muse_group()? == GroupKind::Goals {
                    if self.nodes(*scope, "#hatch-goals-create").await?.is_empty() {
                        return Ok(Read::Unavailable);
                    }
                } else {
                    let mut witnessed = false;
                    for status in self.nodes(*scope, "[role=status],p").await? {
                        let name = self.name(status).await?.to_ascii_lowercase();
                        if name.contains("loading ideas") {
                            return Ok(Read::Loading);
                        }
                        if name.contains("no ideas") || name.contains("ideas will appear") {
                            witnessed = true;
                            break;
                        }
                    }
                    if !witnessed {
                        return Ok(Read::Unavailable);
                    }
                }
            }
            rows
        };
        let mut candidates_with_ids = Vec::new();
        let mut counts = BTreeMap::new();
        for node in candidates {
            let attrs = self.attributes(node).await?;
            let title = if self.muse_group()? == GroupKind::Chats {
                let mut label = ["aria-label", "title"].iter()
                    .find_map(|key| attrs.get(*key).filter(|s| !s.trim().is_empty())).cloned();
                if label.is_none() {
                    if let Some(child) = self.nodes(node, "[title]").await?.first() {
                        label = self.attributes(*child).await?.get("title").cloned();
                    }
                }
                match label.filter(|s| !s.trim().is_empty()) {
                    Some(s) => s.split(|c: char| c.is_whitespace() || c.is_ascii_control())
                        .filter(|part| !part.is_empty()).collect::<Vec<_>>().join(" "),
                    None => self.name(node).await?,
                }
            } else {
                let headings = self.nodes(node, "h3").await?;
                let Some(heading) = headings.first() else {
                    continue;
                };
                self.name(*heading).await?
            };
            if title.is_empty()
                || title.encode_utf16().count() > 240
                || title.chars().any(char::is_control)
            {
                continue;
            }
            let target = if let Some(link) = attrs.get("href") {
                let path = link
                    .strip_prefix(route_origin(&self.routes))
                    .unwrap_or(link);
                let Some(path) = self.muse_group()?.item_path(path) else {
                    continue;
                };
                Target::Link(path)
            } else if self.muse_group()? != GroupKind::Chats {
                Target::Title(title.clone())
            } else {
                continue;
            };
            *counts.entry(target.clone()).or_insert(0) += 1;
            candidates_with_ids.push((CollectionItem { title, target }, node));
        }
        candidates_with_ids.retain(|(item, _)| counts.get(&item.target) == Some(&1));
        candidates_with_ids.truncate(100);
        let selection = self.selection(root, &candidates_with_ids).await?;
        let agent = if self.muse_group()? == GroupKind::Chats {
            self.rendered_agent_name(root).await.ok().flatten()
        } else {
            None
        };
        self.current()?;
        Ok(Read::Ready(candidates_with_ids, selection, agent))
    }
    async fn rendered_agent_name(&self, root: u64) -> Result<Option<String>, ()> {
        // Read the assistant's own badge only. Account menus, media URLs,
        // message text and profile images never cross this boundary.
        for (selector, attr) in [
            ("[data-hatch-avatar-host] [data-hatch-avatar-accessory='status-pill'][aria-label]", "aria-label"),
            ("[data-hatch-speech-bubble-name-visible][title]", "title"),
            ("[data-hatch-avatar-stage='chat-nav'] span[title]", "title"),
        ] {
            let nodes = self.nodes(root, selector).await?;
            let [id] = nodes.as_slice() else { continue };
            let attrs = self.attributes(*id).await?;
            let Some(raw) = attrs.get(attr) else { continue };
            let name = raw.split(|c: char| c.is_whitespace() || c.is_control())
                .filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
            if !name.is_empty() && name.encode_utf16().count() <= 80
                && !name.chars().any(|c| matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
            {
                return Ok(Some(name));
            }
        }
        Ok(None)
    }
    async fn visible_preview_titles(&self, root: u64) -> Result<Vec<String>, ()> {
        let headings = self
            .nodes(
                root,
                "[data-pel-impression='idea_preview_dialog_impression'] h2,[role='dialog'] h2",
            )
            .await?;
        let mut titles = Vec::new();
        for heading in headings {
            let model = self
                .call("DOM.getBoxModel", json!({"nodeId":heading}))
                .await;
            if model.is_ok_and(|v| {
                v["model"]["width"].as_f64().is_some_and(|n| n > 0.)
                    && v["model"]["height"].as_f64().is_some_and(|n| n > 0.)
            }) {
                titles.push(self.name(heading).await?);
            }
        }
        self.current()?;
        Ok(titles)
    }
    async fn selection(&self, root: u64, rows: &[(CollectionItem, u64)]) -> Result<Selection, ()> {
        if self.muse_group()? == GroupKind::Chats {
            return Ok(Selection::Unreported);
        }
        let titles = self.visible_preview_titles(root).await?;
        let path = source_path(&self.routes, &self.url)
            .ok_or(())?
            .split(['?', '#'])
            .next()
            .ok_or(())?;
        let selected = rows.iter().find(|(item, _)| match &item.target {
            Target::Link(link) => link == path,
            Target::Title(title) => titles.as_slice() == std::slice::from_ref(title),
        });
        if let Some((item, _)) = selected {
            return Ok(Selection::Known(Some(item.clone())));
        }
        if self.muse_group()? == GroupKind::Ideas
            || rows
                .iter()
                .all(|(item, _)| matches!(item.target, Target::Link(_)))
        {
            Ok(Selection::Known(None))
        } else {
            Ok(Selection::Unreported)
        }
    }
    pub(super) async fn activate_preview(
        &self,
        node: u64,
        item: &CollectionItem,
    ) -> Result<bool, ()> {
        if !matches!(item.target, Target::Title(_)) || !self.state.borrow().visible {
            return Err(());
        }
        let root = self.root().await?;
        let titles = self.visible_preview_titles(root).await?;
        if !titles.is_empty() {
            return Ok(titles.as_slice() == std::slice::from_ref(&item.title));
        }
        self.call("DOM.scrollIntoViewIfNeeded", json!({"nodeId":node})).await?;
        // Scrolling may recycle a virtualized row. Require the same scoped
        // title and control before dispatching the user's single action.
        let Read::Ready(items, _, _) = self.read().await? else { return Err(()) };
        if !items.iter().any(|(row, id)| row == item && *id == node) {
            return Err(());
        }
        let attrs = self.attributes(node).await?;
        if attrs.contains_key("disabled")
            || attrs.get("aria-disabled").map(String::as_str) == Some("true")
        {
            return Err(());
        }
        self.activate_title(node).await?;
        for _ in 0..12 {
            let titles = self.visible_preview_titles(root).await?;
            if !titles.is_empty() {
                return Ok(titles.as_slice() == std::slice::from_ref(&item.title));
            }
            self.executor.timer(Duration::from_millis(80)).await;
        }
        // Some button-based goal pages expose no verified preview heading.
        // Leave selection unconfirmed instead of claiming the click opened it.
        Ok(false)
    }
    pub(super) async fn activate_title(&self, node: u64) -> Result<(), ()> {
        if !self.state.borrow().visible {
            return Err(());
        }
        let model = self.call("DOM.getBoxModel", json!({"nodeId":node})).await?;
        let bounds = model["model"]["border"]
            .as_array()
            .filter(|a| a.len() == 8)
            .ok_or(())?;
        let nums = bounds
            .iter()
            .map(|v| {
                v.as_f64()
                    .filter(|n| n.is_finite() && n.abs() < 1e6)
                    .ok_or(())
            })
            .collect::<Result<Vec<_>, _>>()?;
        let x = (nums[0] + nums[4]) * 0.5;
        let y = (nums[1] + nums[5]) * 0.5;
        if x < 0. || y < 0. {
            return Err(());
        }
        for (kind, buttons) in [("mousePressed", 1), ("mouseReleased", 0)] {
            if !self.state.borrow().visible {
                return Err(());
            }
            let hit=self.call("DOM.getNodeForLocation",json!({"x":x.round() as i64,"y":y.round() as i64,"includeUserAgentShadowDOM":false})).await?;
            let node_hit = if let Some(id) = hit["nodeId"].as_u64().filter(|id| *id > 0) {
                id
            } else {
                let id = hit["backendNodeId"]
                    .as_u64()
                    .filter(|id| *id > 0)
                    .ok_or(())?;
                self.call(
                    "DOM.pushNodesByBackendIdsToFrontend",
                    json!({"backendNodeIds":[id]}),
                )
                .await?["nodeIds"][0]
                    .as_u64()
                    .ok_or(())?
            };
            if node_hit != node && !self.nodes(node, "*").await?.contains(&node_hit) {
                return Err(());
            }
            self.call(
                "Input.dispatchMouseEvent",
                json!({"type":kind,"x":x,"y":y,"button":"left","buttons":buttons,"clickCount":1}),
            )
            .await?;
        }
        Ok(())
    }
}
