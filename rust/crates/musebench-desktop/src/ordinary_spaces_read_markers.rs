// The original hub serves comments in append order, separately from the
// page's revision. Keep only read fingerprints in this window. Neither a
// member's text nor a read receipt is written to the hub or membership store.
#[derive(Default)]
struct Visit {
    seen: Option<u64>,
    unread: bool,
    comments: Vec<Option<[u8; 32]>>,
}

#[derive(Default)]
pub(super) struct ReadPages(BTreeMap<Key, Visit>);

fn comment_digest(comment: &Value) -> Option<[u8; 32]> {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for field in ["id", "by", "createdAt", "text"] {
        let value = comment[field].as_str()?;
        hash.update(value.len().to_le_bytes());
        hash.update(value.as_bytes());
    }
    hash.update([comment["resolved"].as_bool()? as u8]);
    Some(hash.finalize().into())
}

fn checked_offset(offset: u64, total: usize) -> Option<usize> {
    usize::try_from(offset).ok().filter(|offset| *offset <= total)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn unread_offset_rejects_out_of_bounds() {
    assert_eq!(checked_offset(0, 0), Some(0));
    assert_eq!(checked_offset(200, 200), Some(200));
    assert_eq!(checked_offset(201, 200), None);
    assert_eq!(checked_offset(u64::MAX, 200), None);
}

impl ReadPages {
    fn visit(&self, state: &Value, page: &Value) -> Option<&Visit> {
        self.0.get(&Key::identity(state, Some(page["id"].as_str()?))?)
    }

    pub(super) fn observe(&mut self, state: &Value, mark_revision: bool, posted: bool) {
        let Some(id) = state["page"]["id"].as_str() else { return; };
        let Some(key) = Key::identity(state, Some(id)) else { return; };
        let discussion = &state["discussion"];
        let Some(total) = discussion["total"].as_u64().filter(|n| *n <= 200) else { return; };
        let Some(offset) = discussion["offset"].as_u64().and_then(|n| checked_offset(n, total as usize)) else { return; };
        let Some(rows) = discussion["items"].as_array() else { return; };
        if self.0.len() >= 1000 && !self.0.contains_key(&key) { self.0.pop_first(); }
        let visit = self.0.entry(key).or_default();
        if mark_revision {
            visit.seen = state["page"]["revision"].as_u64();
            visit.unread = false;
        }
        // A contracted list is not an ordinary append. Never project read
        // marks from an older list onto new rows at the same positions.
        if visit.comments.len() > total as usize { visit.comments.clear(); }
        visit.comments.resize(total as usize, None);
        for (row, comment) in rows.iter().enumerate() {
            let Some(position) = offset.checked_add(row) else { break; };
            let Some(mark) = visit.comments.get_mut(position) else { continue; };
            let current = comment_digest(comment);
            if posted && position + 1 == total as usize {
                *mark = current;
            } else if *mark != current {
                // A changed, resolved or reopened comment needs another look.
                *mark = None;
            }
        }
    }

    pub(super) fn newer(&self, state: &Value, page: &Value) -> bool {
        self.visit(state, page).and_then(|v| v.seen).zip(page["revision"].as_u64())
            .is_some_and(|(seen, latest)| latest > seen)
    }

    pub(super) fn unread(&self, state: &Value, page: &Value) -> bool {
        self.visit(state, page).is_none_or(|v|
            v.unread || v.seen.is_none() || v.seen != page["revision"].as_u64())
    }

    pub(super) fn unread_comments(&self, state: &Value, page: &Value) -> usize {
        self.visit(state, page).map_or(0, |v| v.comments.iter().filter(|m| m.is_none()).count())
    }

    pub(super) fn comment_read(&self, state: &Value, index: usize) -> bool {
        self.visit(state, &state["page"]).and_then(|v| v.comments.get(index)).is_some_and(Option::is_some)
    }

    pub(super) fn next_unread(&self, state: &Value) -> Option<usize> {
        let visit = self.visit(state, &state["page"])?;
        let offset = checked_offset(state["discussion"]["offset"].as_u64()?, visit.comments.len())?;
        // Wrap to earlier groups, excluding the one already displayed.
        (offset.saturating_add(5)..visit.comments.len()).chain(0..offset.min(visit.comments.len()))
            .find(|&i| visit.comments[i].is_none()).map(|i| i / 5 * 5)
    }

    pub(super) fn change(&mut self, state: &Value, action: ReadAction, show_resolved: bool) {
        let Some(id) = state["page"]["id"].as_str() else { return; };
        let Some(key) = Key::identity(state, Some(id)) else { return; };
        let Some(visit) = self.0.get_mut(&key) else { return; };
        if let ReadAction::Page(read) = action {
            visit.unread = !read;
            if read { visit.seen = state["page"]["revision"].as_u64(); }
            return;
        }
        let Some(offset) = state["discussion"]["offset"].as_u64().and_then(|n| checked_offset(n, visit.comments.len())) else { return; };
        for (row, comment) in state["discussion"]["items"].as_array().into_iter().flatten().enumerate() {
            let Some(position) = offset.checked_add(row) else { break; };
            if !show_resolved && comment["resolved"] == true { continue; }
            let Some(mark) = visit.comments.get_mut(position) else { continue; };
            match action {
                ReadAction::One(index, false) if index == position => *mark = None,
                ReadAction::One(index, true) if index == position => *mark = comment_digest(comment),
                ReadAction::Visible => *mark = comment_digest(comment),
                _ => {}
            }
        }
    }

    pub(super) fn forget_membership(&mut self, state: &Value) {
        if let Some(member) = state["activeId"].as_str() {
            self.0.retain(|key, _| key.membership != member);
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ReadAction {
    Page(bool),
    One(usize, bool),
    Visible,
}
