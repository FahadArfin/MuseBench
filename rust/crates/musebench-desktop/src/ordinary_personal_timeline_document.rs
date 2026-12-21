//! The two explicit Personal layouts from electron/personal-timeline.mjs.
//! No scripts, input dispatch or text insertion. The only page action is a
//! scroll to a revalidated message in the same top-level document.
use super::*;
use serde_json::json;
use sha2::{Digest, Sha256};

const BLOCKED: &str = concat!(
    "[role='dialog'][aria-modal='true'],dialog[open],input[type='password'],",
    "form[action*='login' i],input[autocomplete='one-time-code']",
);
const EXCLUDED: &str = concat!(
    ":not([hidden],[hidden] *,[aria-hidden='true'],[aria-hidden='true'] *,",
    "[inert],[inert] *,[contenteditable='true'],[contenteditable='true'] *,",
    "[data-private],[data-private] *,[role='dialog'] *,form *,input,textarea,select,",
    "[data-message-item] [data-message-item])",
);
const MESSAGE: &str = "[data-message-item][data-message-role]";
const PROMPT: &str = "[data-message-role='user']";
const REPLY: &str = "[data-message-role='assistant']";

#[derive(PartialEq, Eq)]
struct Entries {
    column: u64,
    pairs: Vec<(u64, Option<u64>)>,
}

impl Document {
    async fn timeline_entries(&self, kind: Kind) -> Result<Entries, ()> {
        if !matches!(&self.scope, Scope::Timeline(_)) { return Err(()); }
        let root = self.root().await?;
        if !self.nodes(root, BLOCKED).await?.is_empty() { return Err(()); }
        let selector = match kind {
            Kind::Destination(PersonalDestination::Bot) | Kind::Thread(_)
                if source_path(&self.routes, &self.url).is_some() => {
                "[data-hatch-chat-content] [role='log'][data-hatch-chat-column]"
            }
            Kind::Destination(PersonalDestination::Chat)
            | Kind::MetaHistory | Kind::MetaTool(MetaTool::NewChat)
                if meta_location(&self.routes, &self.url).is_some() => {
                let composers = self.nodes(root, "[data-testid='composer-input']").await?;
                let [composer] = composers.as_slice() else { return Err(()) };
                if !self.visible(*composer).await { return Err(()); }
                "main,[role='main']"
            }
            _ => return Err(()),
        };
        let columns = self.nodes(root, selector).await?;
        let [column] = columns.as_slice() else { return Err(()) };
        if !self.visible(*column).await { return Err(()); }
        // Query DOM order, not message contents. Two prompts may have identical
        // text. Ignore assistant messages before the first rendered user prompt.
        let all = format!("{MESSAGE}:is({PROMPT},{REPLY}){EXCLUDED}");
        let users = format!("{MESSAGE}{PROMPT}{EXCLUDED}");
        let all = self.bounded_nodes(*column, &all, 4096).await?;
        let users = self.bounded_nodes(*column, &users, 4096).await?;
        if users.is_empty() { return Err(()); }
        let mut pairs = Vec::with_capacity(users.len());
        for node in all {
            if users.get(pairs.len()) == Some(&node) {
                pairs.push((node, None));
            } else if let Some((_, answer)) = pairs.last_mut() {
                answer.get_or_insert(node);
            }
        }
        if pairs.len() != users.len() { return Err(()); }
        Ok(Entries { column: *column, pairs })
    }

    async fn timeline_id(&self, node: u64) -> Result<u64, ()> {
        let result = self.call("DOM.describeNode", json!({
            "nodeId": node, "depth": 0, "pierce": false,
        })).await?;
        result["node"]["backendNodeId"].as_u64().filter(|n| *n > 0).ok_or(())
    }

    // A virtualized list can reuse an element for a new message. Bind the
    // reviewed prompt and stable message keys as well as the backend IDs.
    // Streaming answer text is expected to change between reads.
    async fn timeline_fingerprint(
        &self, node: u64, answer: Option<u64>, preview: Option<&str>,
    ) -> Result<[u8; 32], ()> {
        let mut hash = Sha256::new();
        for (id, role) in [(Some(node), "user"), (answer, "assistant")] {
            let Some(id) = id else { continue };
            let attrs = self.attributes(id).await?;
            if attrs.get("data-message-role").map(String::as_str) != Some(role)
                || !attrs.contains_key("data-message-item")
            {
                return Err(());
            }
            for key in ["id", "data-message-item", "data-message-id"] {
                let value = attrs.get(key).map(String::as_str).unwrap_or("");
                hash.update(value.len().to_le_bytes());
                hash.update(value.as_bytes());
            }
        }
        hash.update(preview.unwrap_or("").as_bytes());
        Ok(hash.finalize().into())
    }

    async fn timeline_bounds(&self, node: u64) -> Result<(f64, f64), ()> {
        let result = self.call("DOM.getBoxModel", json!({"nodeId":node})).await?;
        let model = &result["model"];
        let border = model["border"].as_array().filter(|q| q.len() == 8).ok_or(())?;
        let top = border[1].as_f64().ok_or(())?;
        let bottom = border[5].as_f64().ok_or(())?;
        if bottom <= top || !model["width"].as_f64().is_some_and(|w| w > 0.) {
            return Err(());
        }
        Ok((top, bottom))
    }

    async fn timeline_viewport(&self) -> Result<f64, ()> {
        let result = self.call("Page.getLayoutMetrics", json!({})).await?;
        result["cssVisualViewport"]["clientHeight"].as_f64().filter(|h| *h >= 100.).ok_or(())
    }

    async fn timeline_location(&self, list: &Entries) -> Result<usize, ()> {
        let height = self.timeline_viewport().await?;
        let (start, end) = self.timeline_bounds(list.column).await?;
        let top = start.max(0.);
        let bottom = end.min(height);
        if bottom - top < 50. { return Err(()); }
        let &(last, reply) = list.pairs.last().ok_or(())?;
        let (_, tail) = self.timeline_bounds(reply.unwrap_or(last)).await?;
        if tail >= top && tail <= bottom + 3. { return Ok(list.pairs.len() - 1); }
        let mut low = 0;
        let mut high = list.pairs.len();
        while low < high {
            let middle = (low + high) / 2;
            let (y, _) = self.timeline_bounds(list.pairs[middle].0).await?;
            if y <= top + 50. { low = middle + 1; } else { high = middle; }
        }
        Ok(low.saturating_sub(1))
    }

    async fn timeline_excerpt(&self, node: u64, is_prompt: bool) -> Result<String, ()> {
        let protected = concat!(
            "script,style,noscript,template,iframe,form,input,select,textarea,",
            "[contenteditable],[hidden],[inert],[data-private],[data-testid='composer-input']",
        );
        if !self.nodes(node, protected).await?.is_empty() { return Err(()); }
        let selector = if is_prompt {
            "[data-timeline-text],.hatch-chat-groupable-bubble"
        } else {
            "[data-timeline-text],.prose,.markdown"
        };
        let selector = format!(":is({selector}):not([aria-hidden='true'],[aria-hidden='true'] *,button,button *)");
        let candidates = self.nodes(node, &selector).await?;
        let text = match candidates.as_slice() {
            [only] => *only,
            [] if self.nodes(node, "*").await?.is_empty() => node,
            _ => return Err(()),
        };
        let excluded = "button,[aria-hidden='true'],[data-message-item]";
        if !self.muse_shown(text).await? || !self.nodes(text, excluded).await?.is_empty() {
            return Err(());
        }
        let attrs = self.attributes(text).await?;
        if ["contenteditable", "hidden", "inert", "data-private"].iter().any(|k| attrs.contains_key(*k))
            || attrs.get("aria-hidden").is_some_and(|v| v == "true")
        {
            return Err(());
        }
        let parts = self.scoped_text(text).await?;
        let clean = parts.join(" ").split(|c: char| {
            c.is_control() || c.is_whitespace() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        }).filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" ");
        if clean.is_empty() { return Err(()); }
        let mut chars = clean.chars();
        let mut line: String = chars.by_ref().take(if is_prompt { 130 } else { 220 }).collect();
        if chars.next().is_some() { line.push('…'); }
        Ok(line)
    }

    pub(super) async fn timeline_read(
        &self, kind: Kind, action: Action, previous: Option<(Selection, bool)>,
    ) -> Result<Preview, ()> {
        let list = self.timeline_entries(kind).await?;
        self.call("CSS.enable", json!({})).await?;
        let (index, follow) = match (action, previous) {
            (Action::Locate, _) | (Action::Refresh, Some((_, true))) => {
                (self.timeline_location(&list).await?, true)
            }
            (Action::Preview(index), Some(_)) => (index, false),
            (_, Some((old, _))) => (old.index, false),
            _ => return Err(()),
        };
        let &(node, answer) = list.pairs.get(index).ok_or(())?;
        if !self.muse_shown(node).await? { return Err(()); }
        let reply = match answer {
            Some(id) if self.muse_shown(id).await? => Some(self.timeline_id(id).await?),
            _ => None,
        };
        let prompt = self.timeline_excerpt(node, true).await.ok();
        let selection = Selection {
            index, count: list.pairs.len(), column: self.timeline_id(list.column).await?,
            prompt: self.timeline_id(node).await?, reply,
            fingerprint: self.timeline_fingerprint(node, answer, prompt.as_deref()).await?,
        };
        let jump = match action {
            Action::JumpPrompt => Some(node),
            Action::JumpReply if reply.is_some() => Some(answer.ok_or(())?),
            Action::JumpReply => return Err(()),
            _ => None,
        };
        if let Some((old, _)) = previous {
            // Backend IDs survive a fresh DOM.getDocument. Never treat an old
            // ordinal as authority to scroll after a message was replaced.
            if jump.is_some() && selection != old { return Err(()); }
            if !matches!(action, Action::Locate) && old.column != selection.column { return Err(()); }
            if !follow && self.timeline_id(list.pairs.get(old.index).ok_or(())?.0).await? != old.prompt
            {
                return Err(());
            }
        }
        let excerpt = match answer {
            Some(id) if reply.is_some() => self.timeline_excerpt(id, false).await.ok(),
            _ => None,
        };
        if self.timeline_entries(kind).await? != list { return Err(()); }
        if let Some(target) = jump {
            if !self.muse_shown(target).await? { return Err(()); }
            self.call("DOM.scrollIntoViewIfNeeded", json!({
                "nodeId": target, "rect": {"x":0, "y":0, "width":1, "height":1},
            })).await?;
            let (top, bottom) = self.timeline_bounds(target).await?;
            if bottom <= 0. || top >= self.timeline_viewport().await?
                || self.timeline_entries(kind).await? != list
            {
                return Err(());
            }
        }
        self.current()?;
        Ok(Preview { selection, prompt, reply: excerpt, follow })
    }
}
