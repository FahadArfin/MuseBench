use musebench_platform::ordinary_profile::{SpacesDraftContent, SpacesDraftKey, SpacesDraftRecord};

impl Key {
    fn recovery_key(&self, revision: Option<u64>) -> SpacesDraftKey {
        SpacesDraftKey {
            guest_grant: None,
            membership: self.membership.clone(),
            room: self.room.clone(),
            member: self.member.clone(),
            created_at: self.grant.0.clone(),
            joined_at: self.grant.1.clone(),
            role: self.grant.2.clone(),
            page: self.page.clone(),
            revision,
        }
    }

    fn matches_room(&self, current: &Self) -> bool {
        !self.guest && self.membership == current.membership && self.room == current.room
            && self.member == current.member && self.grant == current.grant
    }

    fn from_recovery(key: &SpacesDraftKey, guest: bool) -> Self {
        Self {
            membership: key.membership.clone(), room: key.room.clone(), member: key.member.clone(),
            guest, grant: (key.created_at.clone(), key.joined_at.clone(), key.role.clone()),
            page: key.page.clone(),
        }
    }
}

impl SpacesUi {
    fn draft_recovery_room(&self, cx: &App) -> Option<Key> {
        if self.busy() || self.unknown || self.membership_stale || self.share.reviewing()
            || self.secret_visible(cx) || self.space_form_dirty(cx) || self.restore_candidate.is_some()
            || self.comparison.is_some() || self.draft_review.is_some() || self.discard_review.is_some()
        {
            return None;
        }
        let state = self.state.as_ref()?;
        if state["conflict"] != false || state.get("pendingJoin").is_some()
            || guest_id(state).is_some() || state["snapshot"]["self"]["role"] != "owner"
            || !ParkedNavigation::local_membership(state, state["activeId"].as_str()?)
        {
            return None;
        }
        Key::identity(state, None)
    }

    // Guest rows use a separate protected namespace and require an independent
    // authenticated host proof in the platform for every store operation.
    fn guest_recovery_room(&self, cx: &App) -> Option<Key> {
        if self.busy() || self.unknown || self.membership_stale || self.share.reviewing()
            || self.secret_visible(cx) || self.space_form_dirty(cx) || self.restore_candidate.is_some()
            || self.comparison.is_some() || self.draft_review.is_some() || self.discard_review.is_some() {
            return None;
        }
        let state = self.state.as_ref()?;
        if state["conflict"] != false || state.get("pendingJoin").is_some()
            || guest_id(state).is_none()
            || !matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor" | "commenter")) {
            return None;
        }
        Key::identity(state, None)
    }
    pub(crate) fn guest_draft_recovery_key(&self, cx: &App) -> Option<SpacesDraftKey> {
        let room = self.guest_recovery_room(cx)?;
        let state = self.state.as_ref()?;
        let page = state["page"]["id"].as_str();
        if page.is_none() && !self.new_note { return None; }
        let revision = state["page"]["revision"].as_u64();
        let key = Key::identity(state, page)?;
        if key.membership != room.membership || key.room != room.room || key.member != room.member
            || key.grant != room.grant || key.guest != room.guest || page.is_some() != revision.is_some() { return None; }
        Some(key.recovery_key(revision))
    }
    // Capture the open editor without removing its text. The platform checks
    // the same page and grant against the authenticated host before storage.
    pub(crate) fn guest_draft_checkpoint(&self, cx: &App) -> Vec<SpacesDraftRecord> {
        let Some(key) = self.guest_draft_recovery_key(cx) else { return Vec::new(); };
        let Some(state) = self.state.as_ref() else { return Vec::new(); };
        let mut records = Vec::new();
        if self.note_dirty(cx) && self.saved_revision == key.revision
            && matches!(key.role.as_str(), "owner" | "editor")
            && (key.page.is_none() || state["page"]["type"] == "note") {
            records.push(SpacesDraftRecord { key: key.clone(), content: SpacesDraftContent::Note {
                title: self.title.read(cx).value().to_string(), body: self.body.read(cx).value().to_string(),
            }});
        }
        let comment = self.comment.read(cx).value();
        if !comment.is_empty() && key.page.is_some()
            && matches!(key.role.as_str(), "owner" | "editor" | "commenter") {
            records.push(SpacesDraftRecord { key, content: SpacesDraftContent::Comment { text: comment.to_string() }});
        }
        records
    }

    pub(crate) fn can_checkpoint_drafts(&self, cx: &App) -> bool {
        self.parked_draft_counts() != (0, 0) && self.draft_recovery_room(cx).is_some()
    }

    // Only the currently verified local owner's parked rows at their original
    // page revision qualify. The profile store independently checks them again.
    pub(crate) fn draft_checkpoint(&self, cx: &App) -> Vec<SpacesDraftRecord> {
        let Some(room) = self.draft_recovery_room(cx) else { return Vec::new(); };
        let Some(state) = &self.state else { return Vec::new(); };
        let current = |key: &Key, revision: Option<u64>, note: bool| {
            key.matches_room(&room) && match (&key.page, revision) {
                (None, None) => note,
                (Some(page), Some(revision)) if revision > 0 => state["snapshot"]["pages"].as_array()
                    .is_some_and(|pages| pages.iter().any(|row| row["id"] == page.as_str()
                        && row["revision"].as_u64() == Some(revision)
                        && (!note || row["type"] == "note"))),
                _ => false,
            }
        };
        let mut records = Vec::new();
        for (key, draft) in &self.note_drafts.0 {
            if current(key, draft.revision, true) {
                records.push(SpacesDraftRecord { key: key.recovery_key(draft.revision),
                    content: SpacesDraftContent::Note { title: draft.title.clone(), body: draft.body.clone() } });
            }
        }
        for (key, draft) in &self.comment_drafts.0 {
            if current(key, draft.revision, false) {
                records.push(SpacesDraftRecord { key: key.recovery_key(draft.revision),
                    content: SpacesDraftContent::Comment { text: draft.text.clone() } });
            }
        }
        records
    }

    pub(crate) fn release_checkpointed(&mut self, records: &[SpacesDraftRecord]) {
        for record in records {
            let key = Key::from_recovery(&record.key, false);
            match &record.content {
                SpacesDraftContent::Note { title, body } => {
                    if self.note_drafts.0.get(&key).is_some_and(|draft| draft.revision == record.key.revision
                        && &draft.title == title && &draft.body == body) {
                        self.note_drafts.0.remove(&key);
                    }
                }
                SpacesDraftContent::Comment { text } => {
                    if self.comment_drafts.0.get(&key).is_some_and(|draft| draft.revision == record.key.revision
                        && &draft.text == text) {
                        self.comment_drafts.0.remove(&key);
                    }
                }
            }
        }
    }

    pub(crate) fn recovery_room_name(&self, membership: &str) -> Option<&str> {
        let state = self.state.as_ref()?;
        if state["activeId"].as_str()? != membership { return None; }
        state["spaces"].as_array()?.iter().find(|item|
            item["id"].as_str() == Some(membership) && item["guest"] != true
        )?["name"].as_str()
    }

    pub(crate) fn draft_recovery_key(&self, cx: &App) -> Option<SpacesDraftKey> {
        let room = self.draft_recovery_room(cx)?;
        let state = self.state.as_ref()?;
        let page = state["page"]["id"].as_str();
        if page.is_none() && !self.new_note { return None; }
        let revision = state["page"]["revision"].as_u64();
        let key = Key::identity(state, page)?;
        if !key.matches_room(&room) || page.is_some() != revision.is_some() { return None; }
        Some(key.recovery_key(revision))
    }

    pub(crate) fn restore_checkpointed(&mut self, key: &SpacesDraftKey, records: &[SpacesDraftRecord],
        window: &mut Window, cx: &mut App) -> bool {
        if self.dirty(cx) || (self.draft_recovery_key(cx).as_ref() != Some(key)
            && self.guest_draft_recovery_key(cx).as_ref() != Some(key)) || self.composing(window, cx)
            || records.is_empty() || records.iter().any(|record| &record.key != key) { return false; }
        let mut note = None;
        let mut comment = None;
        for record in records {
            match &record.content {
                SpacesDraftContent::Note { title, body } if note.is_none() => {
                    note = Some((title.clone(), body.clone()));
                }
                SpacesDraftContent::Comment { text } if comment.is_none() => comment = Some(text.clone()),
                _ => return false,
            }
        }
        if note.is_some() && key.page.is_some() && self.state.as_ref().is_none_or(|s| s["page"]["type"] != "note")
            || comment.is_some() && key.page.is_none() {
            return false;
        }
        if let Some((title, body)) = note {
            self.preview_markdown = false;
            self.title.update(cx, |field,cx| field.set_value(title, window, cx));
            self.body.update(cx, |field,cx| field.set_value(body, window, cx));
        }
        if let Some(text) = comment {
            self.show_comments = true;
            self.comment.update(cx, |field,cx| field.set_value(text, window, cx));
        }
        self.message = "Recovered private draft in the editor. Review it before saving or posting.".into();
        true
    }

    pub(crate) fn private_draft_visible(&self, cx: &App) -> bool {
        self.note_dirty(cx) || !self.comment.read(cx).value().is_empty() || self.parked_draft_counts() != (0, 0)
    }
}


#[cfg(test)]
#[::core::prelude::v1::test]
fn guest_recovery_identity_remains_distinct_from_local_and_never_exposes_grant() {
    let state = json!({"activeId":"m", "spaces":[{"id":"m","guest":true}],
        "snapshot":{"space":{"id":"r","createdAt":"created"},
            "self":{"id":"u","joinedAt":"joined","role":"editor"}},
        "page":{"id":"p","revision":1}});
    let original = Key::from_state(&state).unwrap();
    let portable = original.recovery_key(Some(1));
    assert!(portable.guest_grant.is_none());
    let guest = Key::from_recovery(&portable, true);
    let local = Key::from_recovery(&portable, false);
    assert!(guest == original);
    assert!(guest != local);
    let mut changed = state.clone();
    changed["snapshot"]["self"]["joinedAt"] = json!("new-grant");
    assert!(Key::from_state(&changed).unwrap() != guest);
}
