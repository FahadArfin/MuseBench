// Legacy hosts expose only the head and prior summaries. Native hosts can
// also return one selected body to a member already allowed to restore it.
// Keep both sources within one authenticated session and recheck the head.
#[derive(Default)]
pub(super) struct GuestHistory {
    scope: Option<Value>,
    heads: std::collections::BTreeMap<(String, u64), ObservedHead>,
}

struct ObservedHead {
    summary: Value,
    content: Revision,
    seen: u64,
    fetched: bool,
}

pub(super) fn can_read_revision(state: &Value) -> bool {
    guest_view(state) && state["snapshot"]["canReadRevision"] == true
        && matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor"))
}

fn guest_view(state: &Value) -> bool {
    state["spaces"].as_array().is_some_and(|spaces|
        spaces.iter().any(|r| r["guest"] == true && r["id"] == state["activeId"]))
}

fn scope(state: &Value) -> Option<Value> {
    if !guest_view(state) || state["snapshot"]["self"]["id"].as_str().is_none() {
        return None;
    }
    Some(json!({
        "membership": state["activeId"].as_str()?,
        "space": state["snapshot"]["space"]["id"].as_str()?,
        "created": state["snapshot"]["space"]["createdAt"].as_str()?,
        "member": state["snapshot"]["self"],
    }))
}

impl GuestHistory {
    fn entry(&self, state: &Value, revision: u64) -> Option<&ObservedHead> {
        if self.scope.is_none() || self.scope != scope(state) { return None; }
        let id = state["page"]["id"].as_str()?;
        let entry = self.heads.get(&(id.to_owned(), revision))?;
        if entry.fetched && !can_read_revision(state) { return None; }
        state["history"].as_array()?.contains(&entry.summary).then_some(entry)
    }

    pub(super) fn has(&self, state: &Value, revision: u64) -> bool {
        self.entry(state, revision).is_some()
    }

    pub(super) fn observe(&mut self, state: &Value, artifact: Option<&Value>) {
        let Some(identity) = scope(state) else {
            *self = Self::default();
            return;
        };
        if self.scope.as_ref() != Some(&identity) {
            self.heads.clear();
            self.scope = Some(identity);
        }
        let page = &state["page"];
        let history = state["history"].as_array().map(Vec::as_slice).unwrap_or_default();
        let pages = state["snapshot"]["pages"].as_array().map(Vec::as_slice).unwrap_or_default();
        self.heads.retain(|(id, version), entry| {
            let Some(row) = pages.iter().find(|row| row["id"].as_str() == Some(id.as_str())) else {
                return false;
            };
            let Some(current) = row["revision"].as_u64() else { return false; };
            if current < *version || current - *version >= 30 { return false; }
            if current == *version && (row["title"] != entry.summary["title"]
                || row["updatedAt"] != entry.summary["at"] || row["updatedBy"] != entry.summary["by"]
                || (row["type"] == "artifact") != entry.content.work)
            {
                return false;
            }
            page["id"] != row["id"] || history.contains(&entry.summary)
        });
        let Some(id) = page["id"].as_str() else { return; };
        let Some(revision) = page["revision"].as_u64() else { return; };
        let Some(seen) = state["serial"].as_u64() else { return; };
        let Some(summary) = history.first().filter(|row| {
            row["revision"] == revision && row["title"] == page["title"]
                && row["by"] == page["updatedBy"] && row["at"] == page["updatedAt"]
        }) else {
            self.heads.retain(|(other, _), _| other != id);
            return;
        };
        // Only an explicit Work preview or comparison supplies artifact bytes.
        // Ordinary refreshes can remove stale entries only.
        let Some(content) = Revision::read(page, artifact) else { return; };
        self.remember(id, revision, summary, content, seen, false);
    }

    fn remember(&mut self, id: &str, revision: u64, summary: &Value, content: Revision, seen: u64, fetched: bool) {
        let key = (id.to_owned(), revision);
        if let Some(entry) = self.heads.get_mut(&key) {
            if entry.content == content && &entry.summary == summary {
                entry.seen = seen;
                return;
            }
            // A host must not reuse a revision number for different content.
            self.heads.retain(|(other, _), _| other != id);
            return;
        }
        self.heads.insert(key, ObservedHead { summary: summary.clone(), content, seen, fetched });
        let mut bytes: usize = self.heads.values().map(|entry| entry.content.len()).sum();
        while self.heads.len() > 30 || bytes > 4 * 1024 * 1024 {
            let Some(oldest) = self.heads.iter().min_by_key(|(_, entry)| entry.seen)
                .map(|(key, _)| key.clone()) else { break; };
            let Some(entry) = self.heads.remove(&oldest) else { break; };
            bytes = bytes.saturating_sub(entry.content.len());
        }
    }

    pub(super) fn accept_prior(
        &mut self, before: &Value, fresh: &Value, prior: &Value, revision: u64, head: u64,
    ) -> bool {
        if !can_read_revision(before) || !can_read_revision(fresh)
            || self.scope.is_none() || self.scope != scope(before) || self.scope != scope(fresh)
            || before["serial"].as_u64().and_then(|n| n.checked_add(1)) != fresh["serial"].as_u64()
            || fresh["conflict"] != false || before["page"] != fresh["page"]
            || before["history"] != fresh["history"] || fresh["page"]["revision"] != head
            || revision == 0 || revision >= head || head - revision >= 30 || !self.has(fresh, head)
        {
            return false;
        }
        let Some(seen) = fresh["serial"].as_u64() else { return false; };
        let Some(id) = fresh["page"]["id"].as_str() else { return false; };
        let Some(summary) = fresh["history"].as_array()
            .and_then(|rows| rows.iter().find(|r| r["revision"] == revision)) else { return false; };
        let Some(old) = content(prior, fresh, revision) else { return false; };
        self.remember(id, revision, summary, old, seen, true);
        self.has(fresh, revision)
    }

    fn still_current(&self, prior: &Value, fresh: &Value, revision: u64) -> bool {
        self.scope.is_some() && self.scope == scope(prior) && self.scope == scope(fresh)
            && prior["serial"].as_u64().and_then(|n| n.checked_add(1)) == fresh["serial"].as_u64()
            && fresh["conflict"] == false && prior["page"] == fresh["page"]
            && self.has(prior, revision) && self.has(fresh, revision)
            && fresh["page"]["revision"].as_u64().is_some_and(|head| self.has(fresh, head))
    }

    pub(super) fn compare(&self, prior: &Value, fresh: &Value, revision: u64, head: u64) -> Option<Comparison> {
        if revision >= head || fresh["page"]["revision"] != head || !self.still_current(prior, fresh, revision) {
            return None;
        }
        let old = &self.entry(fresh, revision)?.content;
        let new = &self.entry(fresh, head)?.content;
        Comparison::from_revisions(revision, old, new, true)
    }

    pub(super) fn retain_comparison(&self, comparison: &Comparison, prior: &Value, fresh: &Value) -> bool {
        comparison.guest && self.still_current(prior, fresh, comparison.revision)
    }
}
