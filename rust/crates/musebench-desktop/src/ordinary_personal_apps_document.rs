use super::collection_document::Document;
use super::*;
use serde_json::json;
use std::collections::{HashMap, HashSet};

pub(super) const APPS: [&str; 8] = [
    "Google Drive",
    "Gmail",
    "Google Calendar",
    "Google Contacts",
    "OpenTable",
    "Outlook Calendar",
    "Outlook People",
    "Outlook Email",
];
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Status {
    Connected,
    Unconnected,
    Unknown,
}
impl Status {
    pub(super) fn caption(self) -> &'static str {
        match self {
            Self::Connected => "Connected",
            Self::Unconnected => "Unconnected",
            Self::Unknown => "Unknown",
        }
    }
}

fn card_identity(node: &serde_json::Value) -> Result<String, ()> {
    fn read(
        node: &serde_json::Value,
        root: bool,
        out: &mut String,
        left: &mut usize,
    ) -> Result<(), ()> {
        *left = left.checked_sub(1).ok_or(())?;
        if !root {
            let name = node["nodeName"].as_str().ok_or(())?;
            let button = node["attributes"].as_array().is_some_and(|attrs| {
                attrs
                    .chunks_exact(2)
                    .any(|a| a[0] == "role" && a[1] == "button")
            });
            if matches!(name, "A" | "BUTTON") || button {
                return Ok(());
            }
        }
        if node["nodeType"] == 3 {
            let value = node["nodeValue"].as_str().ok_or(())?;
            if out.len() + value.len() > 2048 {
                return Err(());
            }
            out.push_str(value);
        }
        if let Some(children) = node["children"].as_array() {
            for child in children {
                read(child, false, out, left)?;
            }
        } else if node["childNodeCount"].as_u64().unwrap_or(0) != 0 {
            return Err(());
        }
        Ok(())
    }
    let mut text = String::new();
    read(node, true, &mut text, &mut 128)?;
    Ok(text.split_whitespace().collect::<Vec<_>>().join(" "))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SettingsSection {
    Apps,
    General,
}
impl SettingsSection {
    fn tab(self) -> &'static str {
        match self {
            Self::Apps => "Apps",
            Self::General => "General",
        }
    }
}

impl Document {
    /// Fixed XPath predicates only select the source's exact provider names, their immediate card, and the card's controls.
    async fn apps_nodes(&self, query: &str, limit: usize) -> Result<Vec<u64>, ()> {
        if !self
            .nodes(self.root().await?, "iframe,frame")
            .await?
            .is_empty()
        {
            return Err(());
        }
        let search = self
            .call(
                "DOM.performSearch",
                json!({"query":query,"includeUserAgentShadowDOM":false}),
            )
            .await?;
        let id = search["searchId"]
            .as_str()
            .filter(|s| !s.is_empty() && s.len() <= 256)
            .ok_or(())?;
        let count = search["resultCount"].as_u64();
        let result = if count.is_none_or(|count| count > limit as u64) {
            Err(())
        } else if count == Some(0) {
            Ok(vec![])
        } else {
            // The preceding branch admitted a nonzero count within the limit.
            let count = count.ok_or(())?;
            match self
                .call(
                    "DOM.getSearchResults",
                    json!({"searchId":id,"fromIndex":0,"toIndex":count}),
                )
                .await
            {
                Ok(value) => value["nodeIds"]
                    .as_array()
                    .filter(|ids| u64::try_from(ids.len()).ok() == Some(count))
                    .ok_or(())
                    .and_then(|ids| {
                        ids.iter()
                            .map(|n| n.as_u64().filter(|n| *n != 0).ok_or(()))
                            .collect()
                    }),
                Err(_) => Err(()),
            }
        };
        self.call("DOM.discardSearchResults", json!({"searchId":id}))
            .await?;
        result
    }

    async fn apps_css_visible(
        &self,
        node: u64,
        cache: &mut HashMap<u64, bool>,
    ) -> Result<bool, ()> {
        if let Some(&seen) = cache.get(&node) {
            return Ok(seen);
        }
        let result = self
            .call("CSS.getComputedStyleForNode", json!({"nodeId":node}))
            .await?;
        let mut values = HashMap::new();
        for item in result["computedStyle"].as_array().ok_or(())? {
            let name = item["name"].as_str().ok_or(())?;
            if matches!(name, "display" | "opacity" | "visibility") {
                values.insert(name, item["value"].as_str().ok_or(())?);
            }
        }
        let visible = *values.get("display").ok_or(())? != "none"
            && !matches!(*values.get("visibility").ok_or(())?, "hidden" | "collapse")
            && values
                .get("opacity")
                .ok_or(())?
                .parse::<f32>()
                .map_err(|_| ())?
                > 0.;
        cache.insert(node, visible);
        Ok(visible)
    }

    async fn apps_card(
        &self,
        member: &HashSet<u64>,
        title: &'static str,
        cache: &mut HashMap<u64, bool>,
    ) -> Result<(Status, Option<u64>), ()> {
        // A more elaborate or ambiguous provider page safely yields Unknown for this card.
        let title_match = format!(
            "@aria-label='{title}' or (not(normalize-space(@aria-label)) and string(.)='{title}')"
        );
        let visible = "not(ancestor-or-self::*[@hidden or @inert or @aria-hidden='true'])";
        let label =
            format!("//*[@role='dialog']//*[{title_match}][not(*[{title_match}])][{visible}]");
        let labels = self.apps_nodes(&label, 64).await?;
        let checked: Vec<_> = labels
            .into_iter()
            .filter(|id| member.contains(id))
            .collect();
        let [name] = checked.as_slice() else {
            return Ok((Status::Unknown, None));
        };
        if !self.visible(*name).await {
            return Ok((Status::Unknown, None));
        }
        let control = "self::button or self::a or @role='button'";
        let row = format!("{label}/ancestor::*[position()<=6][.//*[{control}]][1]");
        let cards = self.apps_nodes(&row, 64).await?;
        let cards: Vec<_> = cards.into_iter().filter(|id| member.contains(id)).collect();
        let [card] = cards.as_slice() else {
            return Ok((Status::Unknown, None));
        };
        // The original removes all descendant controls from a clone, including an inner
        // Connect button inside an outer card whose own role is also button.
        let tree = self
            .call(
                "DOM.describeNode",
                json!({"nodeId":card,"depth":8,"pierce":false}),
            )
            .await?;
        if card_identity(&tree["node"])? != title {
            return Ok((Status::Unknown, None));
        }
        let control_path = format!("{row}//*[{control}]");
        let actions = self.apps_nodes(&control_path, 64).await?;
        let actions: Vec<_> = actions
            .into_iter()
            .filter(|id| member.contains(id))
            .collect();
        let [action] = actions.as_slice() else {
            return Ok((Status::Unknown, None));
        };
        if !self.visible(*action).await {
            return Ok((Status::Unknown, None));
        }
        let tree = self
            .apps_nodes(
                &format!("{label}/ancestor-or-self::* | {control_path}/ancestor-or-self::*"),
                128,
            )
            .await?;
        for node in tree {
            if !self.apps_css_visible(node, cache).await? {
                return Ok((Status::Unknown, None));
            }
        }
        let marked = self
            .apps_nodes(&format!("{control_path}[{visible}]"), 64)
            .await?;
        if !marked.contains(action) {
            return Ok((Status::Unknown, None));
        }
        let attrs = self.attributes(*action).await?;
        let raw = match attrs.get("aria-label").filter(|s| !s.is_empty()) {
            Some(name) => name.clone(),
            None => self.scoped_text(*action).await?.concat(),
        };
        Ok(match raw.trim() {
            "Connect"
                if !attrs.contains_key("disabled")
                    && attrs.get("aria-disabled").map(String::as_str) != Some("true") =>
            {
                (Status::Unconnected, Some(*action))
            }
            // Connected rows only expose the card for scrolling. Never pass
            // their action (which may disconnect the account) to activation.
            "Connected" | "Disconnect" => (Status::Connected, Some(*card)),
            _ => (Status::Unknown, None),
        })
    }

    pub(super) async fn open_settings_section(
        &self,
        owner: &str,
        section: SettingsSection,
    ) -> Result<u64, ()> {
        let root = self.root().await?;
        if !self.nodes(root, "iframe,frame").await?.is_empty() {
            return Err(());
        }
        let mut used = HashSet::new();
        let until = Instant::now() + Duration::from_secs(4);
        loop {
            self.current()?;
            let mut dialogs = vec![];
            for id in self.nodes(root, "[role='dialog']").await? {
                if self.visible(id).await {
                    dialogs.push(id);
                }
            }
            let next = match dialogs.as_slice() {
                [dialog] => {
                    if section == SettingsSection::Apps && !self
                        .nodes(
                            *dialog,
                            "input,textarea,select,iframe,frame,[contenteditable=true]",
                        )
                        .await?
                        .is_empty()
                    {
                        return Err(());
                    }
                    let mut names = vec![];
                    for h in self.nodes(*dialog, "h1,h2,h3,[role='heading']").await? {
                        if self.visible(h).await {
                            names.push(self.name(h).await?);
                        }
                    }
                    let attrs = self.attributes(*dialog).await?;
                    let title = attrs.get("aria-label").map(String::as_str);
                    if title != Some("Settings")
                        && !(section == SettingsSection::Apps && title == Some("Apps"))
                        && !names.iter().any(|s| s == "Settings")
                    {
                        return Err(());
                    }
                    let mut observed = names.iter().any(|s| s == section.tab()
                        || (section == SettingsSection::Apps && matches!(s.as_str(), "Connected apps" | "Unconnected apps")));
                    if !observed && section == SettingsSection::General {
                        for link in self.nodes(*dialog, "a[href^='https://accountscenter.meta.com']").await? {
                            if self.visible(link).await && self.name(link).await? == "Accounts Center" {
                                let attrs = self.attributes(link).await?;
                                observed = attrs.get("href").and_then(|href| url::Url::parse(href).ok())
                                    .is_some_and(|url| url.origin().ascii_serialization() == "https://accountscenter.meta.com" && url.username().is_empty() && url.password().is_none());
                            }
                            if observed { break; }
                        }
                    }
                    if observed && self.meta_owner().await? == owner { return Ok(*dialog); }
                    self.apps_navigation(*dialog, "button,[role='tab']", &[section.tab()]).await?
                }
                [] => {
                    let mut menus = vec![];
                    for menu in self.nodes(root, "[role='menu']").await? {
                        if self.visible(menu).await {
                            menus.push(menu);
                        }
                    }
                    match menus.as_slice() {
                        [menu] => {
                            let names: &[&str] = match section {
                                SettingsSection::Apps => &["Apps", "Settings"],
                                SettingsSection::General => &["Settings"],
                            };
                            self.apps_navigation(*menu, "[role='menuitem']", names).await?
                        }
                        [] => {
                            let triggers=self.nodes(root,"nav[data-slot='sidebar'][aria-label='Sidebar'] [data-testid='user-menu-button'][data-slot='dropdown-menu-trigger']").await?;
                            let [t] = triggers.as_slice() else {
                                return Err(());
                            };
                            Some(*t)
                        }
                        _ => return Err(()),
                    }
                }
                _ => return Err(()),
            };
            if Instant::now() >= until {
                return Err(());
            }
            if let Some(node) = next.filter(|n| used.insert(*n)) {
                if self.meta_owner().await? != owner {
                    return Err(());
                }
                let attrs = self.attributes(node).await?;
                if attrs.contains_key("disabled")
                    || attrs.get("aria-disabled").map(String::as_str) == Some("true")
                {
                    return Err(());
                }
                self.activate_title(node).await?;
            }
            self.executor.timer(Duration::from_millis(75)).await;
        }
    }

    pub(super) async fn read_apps(&self, owner: &str, review: Option<usize>) -> Result<Vec<Status>, ()> {
        if review.is_some_and(|index|index>=APPS.len()) { return Err(()); }
        let dialog = self.open_settings_section(owner, SettingsSection::Apps).await?;
        let root = self.root().await?;
        self.call("CSS.enable", json!({})).await?;
        let hydration = Instant::now() + Duration::from_millis(1800);
        let mut previous = None;
        loop {
            self.current()?;
            if !self.nodes(root, "[role='dialog']").await?.contains(&dialog)
                || !self
                    .nodes(
                        dialog,
                        "input,textarea,select,iframe,frame,[contenteditable=true]",
                    )
                    .await?
                    .is_empty()
            {
                return Err(());
            }
            let all = self.bounded_nodes(dialog, "*", 1601).await?;
            if all.len() > 1600 {
                return Err(());
            }
            let member = all.into_iter().collect();
            let mut cache = HashMap::new();
            let mut rows = Vec::with_capacity(APPS.len());
            let mut target = None;
            for title in APPS {
                let (status,node)=self.apps_card(&member, title, &mut cache).await?;
                if review == Some(rows.len()) {
                    target = node.map(|id|(title,status,id));
                }
                rows.push(status);
            }
            if self.meta_owner().await? != owner {
                return Err(());
            }
            if rows.iter().any(|r| !matches!(r, Status::Unknown)) {
                if previous.as_ref() == Some(&rows) {
                    if let Some((title,status,node))=target {
                        // Settings may request a card without having seen this
                        // account. This operation only reveals the reviewed row.
                        self.call("DOM.scrollIntoViewIfNeeded", json!({"nodeId":node})).await?;
                        let members=self.bounded_nodes(dialog, "*",1601).await?;
                        if members.len()>1600 || !self.nodes(root, "[role='dialog']").await?.contains(&dialog) {
                            return Err(());
                        }
                        let members=members.into_iter().collect();
                        if self.apps_card(&members,title,&mut HashMap::new()).await? != (status,Some(node))
                            || self.meta_owner().await? != owner { return Err(()); }
                    }
                    return Ok(rows);
                }
                previous = Some(rows);
            } else {
                previous = None;
                if Instant::now() >= hydration {
                    return Err(());
                }
            }
            if Instant::now() >= hydration { return Err(()); }
            self.executor.timer(Duration::from_millis(80)).await;
        }
    }

    pub(super) async fn start_app_connection(&self, owner: &str, index: usize) -> Result<bool, ()> {
        let title = *APPS.get(index).ok_or(())?;
        let dialog = self.open_settings_section(owner, SettingsSection::Apps).await?;
        let target = |dialog| async move {
            let nodes = self.bounded_nodes(dialog, "*", 1601).await?;
            if nodes.len() > 1600 { return Err(()); }
            let member = nodes.into_iter().collect();
            self.apps_card(&member, title, &mut HashMap::new()).await
        };
        self.call("CSS.enable", json!({})).await?;
        let hydration = Instant::now() + Duration::from_millis(1800);
        let control = loop {
            if self.meta_owner().await? != owner { return Err(()); }
            match target(dialog).await? {
                (Status::Unconnected, Some(control)) => break control,
                (Status::Unknown, _) if Instant::now() < hydration => {
                    self.executor.timer(Duration::from_millis(80)).await;
                }
                _ => return Ok(false),
            }
        };
        self.call("DOM.scrollIntoViewIfNeeded", json!({"nodeId":control})).await?;
        if target(dialog).await? != (Status::Unconnected, Some(control)) || self.meta_owner().await? != owner {
            return Ok(false);
        }
        self.activate_title(control).await?;
        Ok(true)
    }

    async fn apps_navigation(
        &self,
        node: u64,
        selector: &str,
        names: &[&str],
    ) -> Result<Option<u64>, ()> {
        let mut found = vec![];
        for id in self.nodes(node, selector).await? {
            if !self.visible(id).await {
                continue;
            }
            let attrs = self.attributes(id).await?;
            if attrs.contains_key("disabled")
                || attrs.get("aria-disabled").map(String::as_str) == Some("true")
            {
                continue;
            }
            let name = self.name(id).await?;
            if names.contains(&name.as_str()) {
                found.push((name, id));
            }
        }
        for &name in names {
            let ids: Vec<_> = found.iter().filter(|(text, _)| text == name).collect();
            match ids.as_slice() {
                [target] => return Ok(Some(target.1)),
                [] => {}
                _ => return Err(()),
            }
        }
        Ok(None)
    }
}
