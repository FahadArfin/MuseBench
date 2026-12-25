use super::collection_document::{meta_location, Document};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::HashMap;

pub(super) fn conversation(path: &str) -> bool {
    matches!(path.split('/').collect::<Vec<_>>().as_slice(),["","conversation"|"prompt"|"c",id] if !id.is_empty() && id.len()<=200 && id.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c,b'-'|b'_')))
}
fn clean(text: &str) -> String {
    text.split(|c: char| c.is_whitespace() || c.is_ascii_control())
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}
fn short(value: &str) -> String {
    format!("{:x}", Sha256::digest(value.as_bytes()))[..24].to_owned()
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Chat {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) label: String,
    pub(super) path: Option<String>,
    pub(super) provider_pin: bool,
    pub(super) local_pin: bool,
    pub(super) recent: bool,
    title_units: Vec<u16>,
    label_units: Vec<u16>,
}
impl Chat {
    pub(super) fn new(
        owner: &str,
        title: String,
        label: String,
        path: Option<String>,
        provider_pin: bool,
    ) -> Option<Self> {
        if title.is_empty() || label.is_empty() || path.as_deref().is_some_and(|p| !conversation(p))
        {
            return None;
        }
        let title_units = title.encode_utf16().take(240).collect::<Vec<_>>();
        let label_units = label.encode_utf16().take(600).collect::<Vec<_>>();
        let title = String::from_utf16_lossy(&title_units);
        let label = String::from_utf16_lossy(&label_units);
        Some(Self {
            id: short(&format!("{owner}\0{}", path.as_deref().unwrap_or(&title))),
            title,
            label,
            path,
            provider_pin,
            local_pin: false,
            recent: true,
            title_units,
            label_units,
        })
    }
    pub(super) fn merge_local(
        owner: &str,
        mut rows: Vec<Self>,
        store: &Value,
    ) -> Result<Vec<Self>, ()> {
        for saved in store["rows"].as_array().ok_or(())? {
            let path = match &saved["path"] {
                Value::Null => None,
                Value::String(s) => Some(s.clone()),
                _ => return Err(()),
            };
            let mut row = Self::new(
                owner,
                saved["title"].as_str().ok_or(())?.into(),
                saved["label"].as_str().ok_or(())?.into(),
                path,
                false,
            )
            .ok_or(())?;
            if saved["id"].as_str() != Some(&row.id) {
                return Err(());
            }
            if let Some(existing) = rows.iter_mut().find(|r| r.id == row.id) {
                existing.local_pin = true
            } else {
                row.recent = false;
                row.local_pin = true;
                rows.push(row)
            }
        }
        Ok(rows)
    }
    pub(super) fn pin_value(&self) -> Value {
        json!({"titleUtf16":self.title_units,"labelUtf16":self.label_units,"path":self.path})
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Reminder {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) timing: String,
    pub(super) ambiguous: bool,
}
pub(super) struct Scheduled {
    pub(super) composer: u64,
    pub(super) cards: Vec<(Reminder, u64, u64)>,
}
impl Document {
    pub(super) async fn scoped_text(&self, node: u64) -> Result<Vec<String>, ()> {
        let doc = self
            .call(
                "DOM.describeNode",
                json!({"nodeId":node,"depth":8,"pierce":false}),
            )
            .await?;
        fn leaves(node: &Value, remaining: &mut usize, out: &mut Vec<String>) -> Result<(), ()> {
            *remaining = remaining.checked_sub(1).ok_or(())?;
            if node["nodeType"] == 3 {
                let value = node["nodeValue"].as_str().ok_or(())?;
                if value.len() > 8192 {
                    return Err(());
                }
                out.push(value.to_owned());
            }
            if let Some(children) = node["children"].as_array() {
                for child in children {
                    leaves(child, remaining, out)?
                }
            } else if node["childNodeCount"].as_u64().unwrap_or(0) > 0 {
                return Err(());
            }
            Ok(())
        }
        let mut out = Vec::new();
        leaves(&doc["node"], &mut 256, &mut out)?;
        Ok(out)
    }
    pub(super) async fn visible(&self, node: u64) -> bool {
        self.call("DOM.getBoxModel", json!({"nodeId":node}))
            .await
            .is_ok_and(|v| {
                v["model"]["width"].as_f64().is_some_and(|n| n > 0.)
                    && v["model"]["height"].as_f64().is_some_and(|n| n > 0.)
            })
    }
    pub(super) async fn meta_owner(&self) -> Result<String, ()> {
        self.profile_identity().await.map(|(owner, _)| owner)
    }
    pub(super) async fn profile_identity(&self) -> Result<(String, String), ()> {
        let root = self.root().await?;
        let sidebar = self
            .nodes(root, "nav[data-slot='sidebar'][aria-label='Sidebar']")
            .await?;
        let [nav] = sidebar.as_slice() else {
            return Err(());
        };
        let menus = self
            .nodes(
                *nav,
                "div[data-testid='user-menu-button'][data-slot='dropdown-menu-trigger']",
            )
            .await?;
        let [menu] = menus.as_slice() else {
            return Err(());
        };
        let labels = self
            .nodes(*menu, ":scope > span:only-of-type:not(:has(*))")
            .await?;
        let [label] = labels.as_slice() else {
            return Err(());
        };
        let handle = self.scoped_text(*label).await?.concat();
        let handle = handle.trim();
        if handle.is_empty()
            || handle.len() > 100
            || !handle
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
        {
            return Err(());
        }
        for node in self
            .nodes(
                root,
                "[role='dialog'] input[type='password'],form[action*='login']",
            )
            .await?
        {
            if self.visible(node).await {
                return Err(());
            }
        }
        let mut controls = self.nodes(*nav, "button,a,[role='button']").await?;
        controls.extend(
            self.nodes(
                root,
                "[role='dialog'] h1,[role='dialog'] h2,[role='dialog'][aria-label]",
            )
            .await?,
        );
        for control in controls {
            let n = self.name(control).await?.to_ascii_lowercase();
            if [
                "log in",
                "sign in",
                "continue with facebook",
                "continue with instagram",
                "continue with meta",
            ]
            .iter()
            .any(|prefix| {
                n == *prefix || n.strip_prefix(prefix).is_some_and(|s| s.starts_with(' '))
            }) && self.visible(control).await
            {
                return Err(());
            }
        }
        self.current()?;
        let owner = format!(
            "meta:{:x}",
            Sha256::digest(handle.to_ascii_lowercase().as_bytes())
        );
        Ok((owner, handle.to_owned()))
    }
    async fn search_dialog(&self, root: u64) -> Result<Option<u64>, ()> {
        let dialogs = self
            .nodes(
                root,
                "[role='dialog']:has(input[placeholder='Search chats'])",
            )
            .await?;
        if dialogs.is_empty() {
            return Ok(None);
        }
        let [dialog] = dialogs.as_slice() else {
            return Err(());
        };
        let inputs = self
            .nodes(*dialog, "input[placeholder='Search chats']")
            .await?;
        let [input] = inputs.as_slice() else {
            return Err(());
        };
        let tree = self
            .call(
                "Accessibility.getPartialAXTree",
                json!({"nodeId":input,"fetchRelatives":false}),
            )
            .await?;
        if tree["nodes"][0]["ignored"] != false
            || tree["nodes"][0]["role"]["value"] != "textbox"
            || !tree["nodes"][0]["value"]["value"]
                .as_str()
                .unwrap_or_default()
                .trim()
                .is_empty()
        {
            return Err(());
        }
        Ok(Some(*dialog))
    }
    pub(super) async fn history(&self, owner: &str, open: bool) -> Result<Vec<(Chat, u64)>, ()> {
        let root = self.root().await?;
        let mut dialog = self.search_dialog(root).await?;
        if dialog.is_none() && open {
            let node = self.meta_navigation_control(super::MetaTool::Search).await?;
            if self.meta_owner().await? != owner {
                return Err(());
            }
            self.activate_title(node).await?;
            for _ in 0..20 {
                dialog = self.search_dialog(root).await?;
                if dialog.is_some() {
                    break;
                }
                self.executor
                    .timer(std::time::Duration::from_millis(75))
                    .await;
            }
        }
        let dialog = dialog.ok_or(())?;
        // Search often paints its field before the list. Wait for recognized
        // history groups only while the user's query remains empty.
        let mut groups = Vec::new();
        for _ in 0..24 {
            if self.search_dialog(root).await? != Some(dialog) {
                return Err(());
            }
            for group in self.nodes(dialog, "[role='group']").await?.into_iter().take(30) {
                let heading = self.name(group).await?.to_ascii_lowercase();
                if matches!(heading.as_str(),
                    "recent" | "recents" | "pinned" | "pinned chats" | "all chats" | "chat history")
                {
                    groups.push((group, heading));
                }
            }
            if !groups.is_empty() {
                break;
            }
            self.executor.timer(std::time::Duration::from_millis(80)).await;
        }
        if groups.is_empty() {
            return Err(());
        }
        let mut rows = Vec::new();
        let mut by_id: HashMap<String, usize> = HashMap::new();
        let mut ambiguous = std::collections::HashSet::new();
        let (origin, _) = meta_location(&self.routes, &self.url).ok_or(())?;
        let mut scanned = 0;
        for (group, heading) in groups {
            for option in self.bounded_nodes(group, "[role='option']", 500).await? {
                if scanned == 500 {
                    break;
                }
                scanned += 1;
                let parts = self.scoped_text(option).await?;
                let Some(title) = parts.iter().map(|s| clean(s)).find(|s| !s.is_empty()) else {
                    continue;
                };
                let label = clean(&parts.concat());
                let node = self
                    .call("DOM.describeNode", json!({"nodeId":option,"depth":0}))
                    .await?;
                let attrs = if node["node"]["localName"] == "a" {
                    self.attributes(option).await?
                } else {
                    Default::default()
                };
                let link = if let Some(href) = attrs.get("href") {
                    Some(href.clone())
                } else {
                    let links = self.nodes(option, "a[href]").await?;
                    if let [link] = links.as_slice() {
                        self.attributes(*link).await?.get("href").cloned()
                    } else if links.is_empty() {
                        None
                    } else {
                        continue;
                    }
                };
                let path = link.map(|href| href.strip_prefix(origin).unwrap_or(&href).to_owned());
                let Some(mut row) =
                    Chat::new(owner, title, label, path, heading.starts_with("pinned"))
                else {
                    continue;
                };
                if let Some(&i) = by_id.get(&row.id) {
                    if row.path.is_none() {
                        ambiguous.insert(row.id.clone());
                    } else {
                        let old: &(Chat, u64) = &rows[i];
                        row.provider_pin |= old.0.provider_pin;
                        rows[i] = (row, option);
                    }
                } else {
                    by_id.insert(row.id.clone(), rows.len());
                    rows.push((row, option));
                }
            }
        }
        if self.search_dialog(root).await? != Some(dialog) {
            return Err(());
        }
        rows.retain(|(r, _)| !ambiguous.contains(&r.id));
        Ok(rows)
    }
    pub(super) async fn reminders(&self) -> Result<Scheduled, ()> {
        if meta_location(&self.routes, &self.url)
            .map(|(_, p)| p.split(['?', '#']).next().unwrap_or(""))
            != Some("/scheduled")
        {
            return Err(());
        }
        let root = self.root().await?;
        let mut mains = self.nodes(root, "main").await?;
        if mains.is_empty() {
            mains = self.nodes(root, "[data-slot='sidebar-inset']").await?
        }
        let [main] = mains.as_slice() else {
            return Err(());
        };
        let composers = self.nodes(*main, "[data-testid='composer-input']").await?;
        let [composer] = composers.as_slice() else {
            return Err(());
        };
        let cards = self
            .nodes(*main, "*:has(> button[aria-label^='Edit '])")
            .await?;
        let mut result = Vec::new();
        let mut seen: HashMap<String, usize> = HashMap::new();
        for card in cards.into_iter().take(100) {
            let edits = self
                .nodes(card, ":scope > button[aria-label^='Edit ']:not(:disabled)")
                .await?;
            let options = self
                .nodes(card, "button[aria-label='Reminder options']:not(:disabled)")
                .await?;
            let ([edit], [option]) = (edits.as_slice(), options.as_slice()) else {
                continue;
            };
            let attrs = self.attributes(*edit).await?;
            let title = attrs
                .get("aria-label")
                .and_then(|s| s.strip_prefix("Edit "))
                .ok_or(())?
                .trim();
            let mut parts = Vec::new();
            for span in self.nodes(card, "span").await? {
                let part = self.scoped_text(span).await?.concat();
                let part = part.trim();
                if !part.is_empty() && part != title {
                    parts.push(part.to_owned())
                }
            }
            let timing = parts.join(" · ");
            if title.is_empty()
                || title.encode_utf16().count() > 240
                || timing.encode_utf16().count() > 400
            {
                continue;
            }
            let id = short(&serde_json::to_string(&[title, timing.as_str()]).map_err(|_| ())?);
            if let Some(&i) = seen.get(&id) {
                let x: &mut (Reminder, u64, u64) = &mut result[i];
                x.0.ambiguous = true;
            } else {
                seen.insert(id.clone(), result.len());
                result.push((
                    Reminder {
                        id,
                        title: title.into(),
                        timing,
                        ambiguous: false,
                    },
                    *edit,
                    *option,
                ));
            }
        }
        Ok(Scheduled {
            composer: *composer,
            cards: result,
        })
    }
}
