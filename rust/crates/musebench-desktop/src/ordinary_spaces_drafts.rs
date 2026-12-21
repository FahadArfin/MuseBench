//! Unsaved page text stays in this window, bound to its original room and member.
use super::*;
use std::collections::BTreeMap;

#[derive(Clone, Ord, PartialOrd, Eq, PartialEq)]
struct Key {
    membership: String,
    room: String,
    member: String,
    guest: bool,
    grant: (String, String, String),
    page: Option<String>,
}
impl Key {
    fn identity(state: &Value, page: Option<&str>) -> Option<Self> {
        Some(Self {
            membership: state["activeId"].as_str()?.to_owned(),
            room: state["snapshot"]["space"]["id"].as_str()?.to_owned(),
            member: state["snapshot"]["self"]["id"].as_str()?.to_owned(),
            guest: guest_id(state).is_some(),
            grant: (
                state["snapshot"]["space"]["createdAt"].as_str()?.to_owned(),
                state["snapshot"]["self"]["joinedAt"].as_str()?.to_owned(),
                state["snapshot"]["self"]["role"].as_str()?.to_owned(),
            ),
            page: page.map(str::to_owned),
        })
    }
    fn comment(state: &Value, page: &str) -> Option<Self> {
        let snapshot = &state["snapshot"];
        if !matches!(snapshot["self"]["role"].as_str(), Some("owner" | "editor" | "commenter")) {
            return None;
        }
        Self::identity(state, Some(page))
    }
    fn open_comment(state: &Value) -> Option<Self> {
        Self::comment(state, state["page"]["id"].as_str()?)
    }
    fn from_state(state: &Value) -> Option<Self> {
        let snapshot = &state["snapshot"];
        if !matches!(snapshot["self"]["role"].as_str(), Some("owner" | "editor")) {
            return None;
        }
        // An editor might have published a Work artifact over this page
        // since the draft was parked. Preserve the old note's identity so
        // its author can recover it without replacing the new artifact.
        Self::identity(state, state["page"]["id"].as_str())
    }
}
// Bind unsent edits before hiding an inaccessible snapshot. Retain only the
// keys needed to park the user's edits, never the previously shared page.
pub(super) struct ReconnectTarget {
    note: Option<Key>,
    comment: Option<Key>,
    revision: Option<u64>,
    note_was_dirty: bool,
}
impl ReconnectTarget {
    pub(super) fn capture(state: &Value, revision: Option<u64>, note_was_dirty: bool) -> Self {
        Self { note: Key::from_state(state), comment: Key::open_comment(state), revision, note_was_dirty }
    }
    fn same_grant(&self, key: &Key) -> bool {
        self.comment.as_ref().or(self.note.as_ref()).is_some_and(|original|
            original.membership == key.membership && original.room == key.room
                && original.member == key.member && original.guest == key.guest
                && original.grant == key.grant)
    }
}

struct Draft {
    title: String,
    body: String,
    revision: Option<u64>,
}
#[derive(Default)]
pub(super) struct NoteDrafts(BTreeMap<Key, Draft>);
#[derive(Default)]
pub(super) struct CommentDrafts(BTreeMap<Key, CommentDraft>);
struct CommentDraft { text: String, revision: Option<u64> }

fn reconnect_drafts_conflict(notes: &NoteDrafts, comments: &CommentDrafts,
    target: &ReconnectTarget, note_dirty: bool, title: &str, body: &str, comment: &str) -> bool {
    note_dirty && target.note.as_ref()
        .and_then(|key| notes.0.get(key))
        .is_some_and(|draft| draft.title != title || draft.body != body || draft.revision != target.revision)
        || !comment.is_empty() && target.comment.as_ref()
            .and_then(|key| comments.0.get(key))
            .is_some_and(|draft| draft.text != comment || draft.revision != target.revision)
}

fn park_reconnect_drafts(notes: &mut NoteDrafts, comments: &mut CommentDrafts,
    target: &ReconnectTarget, note: bool, title: String, body: String, comment: String) -> Result<(), &'static str> {
    if reconnect_drafts_conflict(notes, comments, target, note, &title, &body, &comment) {
    return Err("Another unsent draft is already retained for this page. Copy the current text before continuing so neither draft is lost.");
    }
    let retained: usize = notes.0.iter().filter(|(key, _)| Some(*key) != target.note.as_ref())
        .map(|(_, v)| v.title.len() + v.body.len()).sum();
    if note && (target.note.is_none() || notes.0.len() >= 100 && !target.note.as_ref().is_some_and(|key| notes.0.contains_key(key))
            || retained + title.len() + body.len() > 8 * 1024 * 1024
            || title.encode_utf16().count() > 160 || body.encode_utf16().count() > 100_000)
        || !comment.is_empty() && (target.comment.is_none() || comments.0.len() >= 100 && !target.comment.as_ref().is_some_and(|key| comments.0.contains_key(key))
            || comment.encode_utf16().count() > 4000)
    {
    return Err("Copy your unsent text before continuing. This window cannot retain another draft.");
    }
    if let Some(key) = target.note.as_ref().filter(|_| note) {
        notes.0.insert(key.clone(), Draft { title, body, revision: target.revision });
    }
    if let Some(key) = target.comment.as_ref().filter(|_| !comment.is_empty()) {
        comments.0.insert(key.clone(), CommentDraft { text: comment, revision: target.revision });
    }
    Ok(())
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn reconnect_parking_never_overwrites_distinct_parked_text() {
    let state = json!({"activeId":"m", "spaces":[{"id":"m","guest":false}],
        "snapshot":{"space":{"id":"r","createdAt":"created"},
        "self":{"id":"u","joinedAt":"joined","role":"editor"}},"page":{"id":"p"}});
    let target = ReconnectTarget::capture(&state, Some(1), false);
    let mut notes = NoteDrafts::default();
    let mut comments = CommentDrafts::default();
    notes.0.insert(target.note.clone().unwrap(), Draft { title:"title".into(), body:"first".into(), revision:Some(1) });
    comments.0.insert(target.comment.clone().unwrap(), CommentDraft { text:"comment".into(), revision:Some(1) });
    assert!(!reconnect_drafts_conflict(&notes, &comments, &target, true, "title", "first", "comment"));
    assert!(reconnect_drafts_conflict(&notes, &comments, &target, true, "title", "second", "comment"));
    assert!(reconnect_drafts_conflict(&notes, &comments, &target, true, "title", "first", "other"));
    let newer = ReconnectTarget::capture(&state, Some(2), false);
    assert!(reconnect_drafts_conflict(&notes, &comments, &newer, true, "title", "first", ""));
    // Exercise the same admission and insertion used by reconnect, including
    // an intentional clear and an existing conflicting retained note.
    assert!(park_reconnect_drafts(&mut notes, &mut comments, &target, true,
        String::new(), String::new(), String::new()).is_err());
    assert_eq!(notes.0.get(target.note.as_ref().unwrap()).unwrap().body, "first");
    notes.0.clear();
    assert!(park_reconnect_drafts(&mut notes, &mut comments, &target, true,
        String::new(), String::new(), String::new()).is_ok());
    let cleared = notes.0.get(target.note.as_ref().unwrap()).unwrap();
    assert!(cleared.title.is_empty() && cleared.body.is_empty());
    assert_eq!(cleared.revision, Some(1));
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn reconnect_parking_rejects_oversized_comment_without_inserting_note() {
    let state = json!({"activeId":"fixture", "spaces":[{"id":"fixture","guest":false}],
        "snapshot":{"space":{"id":"room","createdAt":"created"},
        "self":{"id":"member","joinedAt":"joined","role":"editor"}},"page":{"id":"page"}});
    let target = ReconnectTarget::capture(&state, Some(7), true);
    let mut notes = NoteDrafts::default();
    let mut comments = CommentDrafts::default();
    let result = park_reconnect_drafts(&mut notes, &mut comments, &target, true,
        "draft title".into(), "unsent note".into(), "x".repeat(4001));
    assert!(result.is_err());
    assert!(notes.0.is_empty());
    assert!(comments.0.is_empty());
    park_reconnect_drafts(&mut notes, &mut comments, &target, true,
        "draft title".into(), "unsent note".into(), "x".repeat(4000)).unwrap();
    assert_eq!(notes.0.get(target.note.as_ref().unwrap()).unwrap().body, "unsent note");
    assert_eq!(comments.0.get(target.comment.as_ref().unwrap()).unwrap().text.len(), 4000);
}
include!("ordinary_spaces_read_markers.rs");
impl CommentDrafts {
    pub(super) fn forget_membership(&mut self, state: &Value) {
        if let Some(member) = state["activeId"].as_str() {
            self.0.retain(|key, _| key.membership != member);
        }
    }
}
impl NoteDrafts {
    pub(super) fn forget_membership(&mut self, state: &Value) {
        if let Some(member) = state["activeId"].as_str() {
            self.0.retain(|key, _| key.membership != member);
        }
    }
}
// Uncertain transport outcomes keep parked text, but only an exact, verified
// Key can retrieve it. Confirmed stale membership retains its existing purge.
pub(super) fn hide_parked_for_membership(notes: &mut NoteDrafts, comments: &mut CommentDrafts,
    state: &Value, forget: bool) {
    if forget {
        notes.forget_membership(state);
        comments.forget_membership(state);
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn uncertain_disconnect_preserves_parked_text_without_rebinding_grant() {
    let state = json!({"activeId":"m", "spaces":[{"id":"m","guest":true}],
        "snapshot":{"space":{"id":"r","createdAt":"created"},
        "self":{"id":"u","joinedAt":"joined","role":"editor"}},
        "page":{"id":"page-a"}});
    let key = Key::from_state(&state).unwrap();
    let mut notes = NoteDrafts::default();
    let mut comments = CommentDrafts::default();
    notes.0.insert(key.clone(), Draft {title:"private".into(),body:"draft".into(),revision:Some(1)});
    comments.0.insert(key.clone(), CommentDraft {text:"unsent".into(),revision:Some(1)});
    hide_parked_for_membership(&mut notes, &mut comments, &state, false);
    assert!(notes.0.contains_key(&key) && comments.0.contains_key(&key));
    let mut hidden = state.clone();
    hidden["snapshot"] = Value::Null;
    assert!(Key::from_state(&hidden).is_none());
    let mut changed = state.clone();
    changed["snapshot"]["self"]["joinedAt"] = json!("new-grant");
    let changed_key = Key::from_state(&changed).unwrap();
    assert!(!notes.0.contains_key(&changed_key) && !comments.0.contains_key(&changed_key));
    let target = ReconnectTarget::capture(&state, Some(1), false);
    assert!(target.same_grant(&key));
    assert!(!target.same_grant(&changed_key));
    let mut other_page = key.clone(); other_page.page = Some("page-b".into());
    assert!(target.same_grant(&other_page));
    let mut local_state = state.clone(); local_state["spaces"][0]["guest"] = json!(false);
    let local_key = Key::from_state(&local_state).unwrap();
    assert!(!target.same_grant(&local_key));
    assert!(ReconnectTarget::capture(&local_state, Some(1), false).same_grant(&local_key));
    hide_parked_for_membership(&mut notes, &mut comments, &state, true);
    assert!(notes.0.is_empty() && comments.0.is_empty());
}

impl SpacesUi {
    // Parked drafts exist only in this window; they are intentionally outside
    // dirty(), which governs ordinary navigation and editor operations.
    // Caller must first revalidate the retained original grant, and bind the
    // result to the unchanged parked-draft fingerprint.
    fn fenced_draft_parts(&self) -> impl Iterator<Item = [&str; 5]> {
        let target = self.reconnect.as_ref().and_then(|r| r.target.as_ref());
        let notes = self.note_drafts.0.iter()
            .filter(move |(key, _)| target.is_some_and(|t| t.same_grant(key)))
            .map(|(key, draft)| [
                "Note draft · ", key.page.as_deref().unwrap_or("new page"), "\n",
                draft.title.as_str(), draft.body.as_str(),
            ]);
        let comments = self.comment_drafts.0.iter()
            .filter(move |(key, _)| target.is_some_and(|t| t.same_grant(key)))
            .map(|(key, draft)| [
                "Unsent comment · ", key.page.as_deref().unwrap_or("new page"), "",
                "", draft.text.as_str(),
            ]);
        notes.chain(comments)
    }

    pub(super) fn has_fenced_drafts(&self) -> bool {
        self.fenced_draft_parts().next().is_some()
    }

    // Keep layout bounded even when many pages have multi-megabyte drafts.
    // Only the explicit, reauthorized clipboard action builds the whole text.
    pub(super) fn fenced_draft_preview(&self) -> Option<String> {
        let mut parts = self.fenced_draft_parts();
        let [label, page, separator, title, body] = parts.next()?;
        let mut preview = format!("{label}{page}{separator}{title}\n");
        let mut chars = body.chars();
        preview.extend(chars.by_ref().take(600));
        if chars.next().is_some() || parts.next().is_some() {
            preview.push_str("\n… Preview shortened. Copy includes all verified drafts for this membership.");
        }
        Some(preview)
    }

    pub(super) fn fenced_draft_text(&self) -> Option<String> {
        let mut text = String::new();
        for [label, page, separator, title, body] in self.fenced_draft_parts() {
            if !text.is_empty() { text.push_str("\n\n"); }
            for part in [label, page, separator, title, "\n", body] { text.push_str(part); }
        }
        (!text.is_empty()).then_some(text)
    }
    pub(crate) fn parked_draft_counts(&self) -> (usize, usize) {
        (self.note_drafts.0.len(), self.comment_drafts.0.len())
    }

    pub(crate) fn parked_draft_review(&self) -> Option<[u8; 32]> {
        use sha2::{Digest, Sha256};
        if self.parked_draft_counts() == (0, 0) { return None; }
        fn add(hash: &mut Sha256, value: &str) {
            hash.update(value.len().to_le_bytes());
            hash.update(value.as_bytes());
        }
        fn key(hash: &mut Sha256, key: &Key) {
            for value in [&key.membership, &key.room, &key.member, &key.grant.0,
                &key.grant.1, &key.grant.2] { add(hash, value); }
            hash.update([u8::from(key.guest), u8::from(key.page.is_some())]);
            if let Some(page) = &key.page { add(hash, page); }
        }
        let mut hash = Sha256::new();
        for (identity, draft) in &self.note_drafts.0 {
            hash.update([b'N']);
            key(&mut hash, identity);
            add(&mut hash, &draft.title);
            add(&mut hash, &draft.body);
            hash.update([u8::from(draft.revision.is_some())]);
            if let Some(revision) = draft.revision { hash.update(revision.to_le_bytes()); }
        }
        for (identity, comment) in &self.comment_drafts.0 {
            hash.update([b'C']);
            key(&mut hash, identity);
            add(&mut hash, &comment.text);
            hash.update([u8::from(comment.revision.is_some())]);
            if let Some(revision) = comment.revision { hash.update(revision.to_le_bytes()); }
        }
        Some(hash.finalize().into())
    }

    pub(crate) fn discard_reviewed_parked_drafts(&mut self, review: [u8; 32]) -> bool {
        if self.busy() || self.parked_draft_review() != Some(review) { return false; }
        self.note_drafts.0.clear();
        self.comment_drafts.0.clear();
        true
    }
}

impl SpacesUi {
    pub(super) fn park_for_reconnect(&mut self, w: &mut Window, cx: &mut App) -> bool {
        if !self.membership_stale || self.busy() || self.unknown || self.space_form_dirty(cx)
            || self.composing(w, cx)
        { return false; }
        let Some(target) = self.reconnect.as_ref().and_then(|r| r.target.as_ref()) else { return false; };
        let title = self.title.read(cx).value().to_string();
        let body = self.body.read(cx).value().to_string();
        let comment = self.comment.read(cx).value().to_string();
        let note = self.note_dirty(cx);
        if let Err(message) = park_reconnect_drafts(&mut self.note_drafts, &mut self.comment_drafts,
            target, note, title, body, comment) {
            self.message = message.into();
            return false;
        }
        self.title.update(cx, |v,cx| v.set_value("",w,cx));
        self.body.update(cx, |v,cx| v.set_value("",w,cx));
        self.comment.update(cx, |v,cx| v.set_value("",w,cx));
        true
    }
    pub(super) fn has_comment_draft(&self, state: &Value, id: &str, cx: &App) -> bool {
        if state["page"]["id"] == id { return !self.comment.read(cx).value().is_empty(); }
        Key::comment(state, id).is_some_and(|key| self.comment_drafts.0.contains_key(&key))
    }
    pub(super) fn draft_summary(&self, state: &Value, page: Option<&str>, cx: &App) -> Option<(String, Option<u64>)> {
        if !matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor")) {
            return None;
        }
        if state["page"]["id"].as_str() == page {
            return self.note_dirty(cx).then(|| (self.title.read(cx).value().to_string(), self.saved_revision));
        }
        let draft = self.note_drafts.0.get(&Key::identity(state, page)?)?;
        Some((draft.title.clone(), draft.revision))
    }
    pub(super) fn parked_text(&self, id: &str, serial: u64) -> Option<String> {
        let state = self.state.as_ref()?;
        if self.busy() || self.unknown || self.membership_stale || state["serial"] != serial
            || state["page"]["id"] == id
            || !state["snapshot"]["pages"].as_array()?.iter().any(|p|p["id"] == id)
        {
            return None;
        }
        let key = Key::comment(state, id)?;
        let mut parts = Vec::new();
        if matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor")) {
            if let Some(draft) = self.note_drafts.0.get(&key) {
                parts.push(draft.title.as_str());
                parts.push(draft.body.as_str());
            }
        }
        if let Some(comment) = self.comment_drafts.0.get(&key) {
            parts.push(comment.text.as_str());
        }
        (!parts.is_empty()).then(|| parts.join("\n\n"))
    }
    pub(super) fn begin_new_note(&mut self, w: &mut Window, cx: &mut App) {
        if self.unknown || self.busy() || self.membership_stale
            || self.state.as_ref().is_none_or(|s| s["conflict"] == true
                || !matches!(s["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor")))
            || !self.retain_page_before_navigation(w, cx)
        {
            return;
        }
        if let Some(state) = self.state.as_mut() {
            state["page"] = Value::Null;
            state["history"] = json!([]);
            state["discussion"] = json!({"offset":0, "total":0, "items":[]});
        }
        self.draft_review = None;
        self.restore_candidate = None;
        self.comparison = None;
        self.discard_review = None;
        self.share.reset();
        self.clear_comment_jump(w, cx);
        self.show_comments = false;
        self.show_history = false;
        self.preview_markdown = false;
        self.new_note = true;
        self.saved_revision = None;
        self.saved_title.clear();
        self.saved_body.clear();
        self.title.update(cx, |v,cx| v.set_value("",w,cx));
        self.body.update(cx, |v,cx| v.set_value("",w,cx));
        self.comment.update(cx, |v,cx| v.set_value("",w,cx));
        self.resume_note_draft(w, cx);
        self.title.update(cx, |field,cx| field.focus(w,cx));
    }
    pub(super) fn forget_comment_draft(&mut self) {
        if let Some(key) = self.state.as_ref().and_then(Key::open_comment) {
            self.comment_drafts.0.remove(&key);
        }
    }
    pub(super) fn retain_page_before_navigation(&mut self, w: &mut Window, cx: &mut App) -> bool {
        if !self.retain_note_before_navigation(w, cx) || self.space_form_dirty(cx) {
            return false;
        }
        let comment = self.comment.read(cx).value();
        if comment.is_empty() {
            self.forget_comment_draft();
            return true;
        }
        let Some(key) = self.state.as_ref().and_then(Key::open_comment) else { return false; };
        if comment.encode_utf16().count() > 4000
            || self.comment_drafts.0.len() >= 100 && !self.comment_drafts.0.contains_key(&key)
        {
            self.message = "Finish or discard this comment before switching pages.".into();
            return false;
        }
        let revision = self.state.as_ref().and_then(|state| state["page"]["revision"].as_u64());
        self.comment_drafts.0.insert(key, CommentDraft { text: comment.to_string(), revision });
        true
    }
    pub(super) fn resume_comment_draft(&mut self, w: &mut Window, cx: &mut App) {
        let draft = self.state.as_ref().and_then(Key::open_comment)
            .and_then(|key| self.comment_drafts.0.remove(&key)).map(|draft| draft.text).unwrap_or_default();
        if !draft.is_empty() {
            self.show_comments = true;
            self.message = "Unsent comment restored.".into();
        }
        if self.comment.read(cx).value().as_ref() != draft {
            self.comment.update(cx, |input,cx| input.set_value(draft, w, cx));
        }
    }
    pub(super) fn note_dirty(&self, cx: &App) -> bool {
        self.title.read(cx).value().as_ref() != self.saved_title
            || self.body.read(cx).value().as_ref() != self.saved_body
            || self.membership_stale && self.reconnect.as_ref()
                .and_then(|r| r.target.as_ref()).is_some_and(|target| target.note_was_dirty)
    }
    pub(super) fn note_draft_stale(&self) -> bool {
        self.state
            .as_ref()
            .is_some_and(|state| state["page"]["revision"].as_u64() != self.saved_revision)
    }
    pub(super) fn retain_note_before_navigation(&mut self, w: &mut Window, cx: &mut App) -> bool {
        if self.composing(w, cx) {
            self.message = "Finish composing before switching pages.".into();
            return false;
        }
        let Some(key) = self.state.as_ref().and_then(Key::from_state) else {
            return !self.note_dirty(cx);
        };
        if !self.note_dirty(cx) {
            self.note_drafts.0.remove(&key);
            return true;
        }
        let title = self.title.read(cx).value();
        let body = self.body.read(cx).value();
        let retained: usize = self
            .note_drafts
            .0
            .iter()
            .filter(|(k, _)| **k != key)
            .map(|(_, d)| d.title.len() + d.body.len())
            .sum();
        if title.encode_utf16().count() > 160
            || body.encode_utf16().count() > 100000
            || retained + title.len() + body.len() > 8 * 1024 * 1024
            || self.note_drafts.0.len() >= 100 && !self.note_drafts.0.contains_key(&key)
        {
            self.message="This window cannot retain another draft. Save or discard your edits before switching pages.".into();
            return false;
        }
        self.note_drafts.0.insert(
            key,
            Draft {
                title: title.to_string(),
                body: body.to_string(),
                revision: self.saved_revision,
            },
        );
        true
    }
    pub(super) fn forget_open_draft(&mut self) {
        if let Some(state) = &self.state {
            if let Some(key) = Key::from_state(state) {
                self.note_drafts.0.remove(&key);
            }
        }
    }
    pub(super) fn resume_note_draft(&mut self, w: &mut Window, cx: &mut App) {
        let Some(key) = self.state.as_ref().and_then(Key::from_state) else {
            return;
        };
        let Some(draft) = self.note_drafts.0.remove(&key) else {
            return;
        };
        self.saved_revision = draft.revision;
        self.preview_markdown = false;
        self.new_note = key.page.is_none();
        self.title
            .update(cx, |input, cx| input.set_value(draft.title, w, cx));
        self.body
            .update(cx, |input, cx| input.set_value(draft.body, w, cx));
        self.message=if self.note_draft_stale(){"The saved page changed while you were away. Save your draft as a separate page or reload the latest revision."}else{"Unsaved page draft restored."}.into();
    }
}

include!("ordinary_spaces_draft_recovery.rs");
