use super::*;
use musebench_platform::ordinary_profile::{ColdComposerError, OrdinarySavedComposer};

pub(super) struct Review {
    token: Arc<()>,
    selection: Option<Selection>,
    profile: Arc<OrdinaryProfile>,
    draft: OrdinarySavedComposer,
    text: String,
    replay: bool,
}

fn combined(before: &str, excerpt: &str) -> Result<String, &'static str> {
    // A suffix inside an existing sentence is not an earlier append. Only
    // reject the exact draft or a complete prior entry separated by the same
    // blank line this function adds.
    if before.strip_suffix(excerpt).is_some_and(|prefix| prefix.is_empty() || prefix.ends_with("\n\n")) {
        return Err("This excerpt is already at the end of the saved draft.");
    }
    let separator = if before.is_empty() { "" } else { "\n\n" };
    // Bound the concatenation before allocating it, including the separator.
    // Both strings can originate from retained conversation data.
    if before.contains('\0') || excerpt.contains('\0')
        || before.encode_utf16().count().saturating_add(separator.len())
            .saturating_add(excerpt.encode_utf16().count()) > 16_000
    {
        return Err("The combined draft can’t be saved. Copy a shorter selection instead.");
    }
    Ok(format!("{before}{separator}{excerpt}"))
}

impl Review {
    pub(super) fn render(
        &self, panel: Div, serial: u64, busy: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let token = self.token.clone();
        let cancel = token.clone();
        let before = self.draft.view();
        panel.child(format!("Review the resulting {} draft · {} / 16,000", before.mode, self.text.encode_utf16().count()))
            .child(if self.replay {"Only the saved prompt text is appended. Its original attachments, tools and context are not replayed. This chat’s current context, draft mode and existing attachments still apply if you later send it. Nothing will be sent now."} else {"Only the viewed message text is included. The draft keeps its mode and attachments. Nothing will be sent."})
            .child(div().id("ordinary.library.excerpt.preview").max_h(px(260.)).overflow_y_scroll().child(self.text.clone()))
            .child(Button::new("ordinary.library.excerpt.confirm").label(if self.replay {"Add prompt to unsent draft"} else {"Append excerpt to this chat’s draft"})
                .on_activate(busy, cx.listener(move |view, _, w, cx| {
                    view.confirm_library_excerpt(serial, &token, w, cx);
                })))
            .child(Button::new("ordinary.library.excerpt.cancel").label("Cancel excerpt")
                .on_activate(busy, cx.listener(move |view, _, _, cx| {
                    if view.busy() || view.chat_library.generation != serial { return; }
                    if let Some(reader) = &mut view.chat_library.reading {
                        if reader.excerpt.as_ref().is_some_and(|r| Arc::ptr_eq(&r.token, &cancel)) {
                            reader.excerpt = None;
                            view.chat_library.notice.clear();
                            cx.notify();
                        }
                    }
                })))
    }
}

impl OrdinaryStartupView {
    fn library_excerpt_ready(&mut self, serial: u64, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.busy() || self.closing || self.section != Section::Code || !self.chat_library.visible
            || self.chat_library.generation != serial || self.local_cli.connected_muse()
            || self.selected != self.saved.sidebar.active
        { return false; }
        if self.composer.blocks_mobile_send(w, cx) || self.composer_review_open()
            || self.prompt_queue.dirty(w, cx)
        {
            self.chat_library.notice = "Finish or discard your draft and queue edits before appending an excerpt.".into();
            cx.notify();
            return false;
        }
        true
    }

    pub(super) fn review_library_excerpt(
        &mut self, serial: u64, at: (usize, usize), w: &mut Window, cx: &mut Context<Self>,
    ) {
        self.review_library_text(serial,at,false,w,cx);
    }

    pub(super) fn review_library_replay(
        &mut self, serial: u64, at: (usize, usize), w: &mut Window, cx: &mut Context<Self>,
    ) {
        self.review_library_text(serial,at,true,w,cx);
    }

    fn review_library_text(
        &mut self, serial:u64, at:(usize,usize), replay:bool, w:&mut Window, cx:&mut Context<Self>,
    ) {
        if !self.library_excerpt_ready(serial, w, cx) { return; }
        let Some(reader) = self.chat_library.reading.as_ref() else { return };
        if reader.excerpt.is_some() || at != (reader.current, reader.part) || reader.chat.owner.archived { return; }
        let Some(entry) = reader.chat.messages.get(at.0) else { return };
        let Some(range) = reader.ranges.get(at.1) else { return };
        if !matches!(entry.role.as_str(), "assistant" | "user") || entry.text.contains('\0') { return; }
        if replay && (entry.role!="user" || entry.truncated || entry.omitted_size.is_some()) {return;}
        let body = if replay {entry.text.as_str()} else {&entry.text[range.clone()]};
        if body.trim().is_empty() { return; }
        let owner = reader.chat.owner.clone();
        let id = entry.id.clone();
        let revision = entry.revision.clone();
        let excerpt = if replay { body.to_owned() } else { format!("Saved conversation excerpt ({} · {} · message {} · {} · part {} of {}{}):\n{}",
            owner.title, entry.role, id, entry.at.as_deref().unwrap_or("date unavailable"),
            at.1 + 1, reader.ranges.len(), if entry.truncated { " · shortened capture" } else { "" }, body) };
        let selection = self.selected.clone();
        let profile = self.saved.profile.clone();
        self.chat_library.excerpt_pending = true;
        self.chat_library.notice = "Checking the message and saved draft…".into();
        let job = cx.background_executor().spawn(async move {
            let deadline = Instant::now() + Duration::from_secs(8);
            let stale = "This message or draft could not be verified. Reopen the chat and review it again.";
            // Open the destination first. The same composer checks its database
            // stamp, epoch and original draft inside the eventual save transaction.
            let draft = OrdinarySavedComposer::open(profile.clone(), &owner.project_id, &owner.id, deadline)
                .map_err(|_| stale)?;
            let source = OrdinarySavedRelations::read_linked_history(
                profile.clone(), &owner.project_id, &owner.id, Some((&owner.updated_at, false)),
                Some((&id, &revision)), deadline,
            ).map_err(|_| stale)?;
            if source["owner"]["title"] != owner.title || source["index"].as_u64() != Some(at.0 as u64) {
                return Err(stale);
            }
            let text = combined(&draft.view().text, &excerpt)?;
            Ok(Review { token: Arc::new(()), selection, profile, draft, text, replay })
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, _, cx| {
                view.chat_library.excerpt_pending = false;
                cx.notify();
                if view.closing || view.chat_library.generation != serial || !view.chat_library.visible { return; }
                let Some(reader) = &mut view.chat_library.reading else { return };
                if (reader.current, reader.part) != at { return; }
                match result {
                    Ok(review) if review.selection == view.selected && Arc::ptr_eq(&review.profile,&view.saved.profile) => {
                        reader.excerpt = Some(review);
                        view.chat_library.notice.clear();
                    }
                    Ok(_) => view.chat_library.notice = "Selection changed. Review the excerpt again.".into(),
                    Err(reason) => view.chat_library.notice = reason.into(),
                }
            });
        }).detach();
        cx.notify();
    }

    fn confirm_library_excerpt(
        &mut self, serial: u64, token: &Arc<()>, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if !self.library_excerpt_ready(serial, w, cx) { return; }
        let Some(reader) = &mut self.chat_library.reading else { return };
        if reader.excerpt.as_ref().is_none_or(|r| !Arc::ptr_eq(&r.token, token) || r.selection != self.selected || !Arc::ptr_eq(&r.profile,&self.saved.profile)) {
            return;
        }
        let Some(Review { mut draft, text, replay, .. }) = reader.excerpt.take() else { return };
        let target = Selection { project_id: reader.chat.owner.project_id.clone(), task_id: Some(reader.chat.owner.id.clone()) };
        self.chat_library.excerpt_pending = true;
        self.chat_library.notice = "Saving the reviewed draft…".into();
        let job = cx.background_executor().spawn(async move {
            let mode = draft.view().mode.clone();
            draft.save_text(&text, &mode, Instant::now() + Duration::from_secs(8))?;
            Ok::<_, ColdComposerError>(draft)
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                view.chat_library.excerpt_pending = false;
                let current = view.selected.as_ref() == Some(&target) && view.saved.sidebar.active == view.selected;
                // An append to another chat also advances the database stamp.
                // Never detach a composer or queue editor with pending local input.
                if result.is_ok() || matches!(&result, Err(ColdComposerError::Unknown)) {
                    if !current && !view.composer.busy() && !view.composer_review_open()
                        && !view.composer.blocks_mobile_send(w, cx)
                    {
                        view.composer.detach();
                    }
                    if view.prompt_queue.side_source().is_some() && !view.prompt_queue.dirty(w, cx) {
                        view.prompt_queue.dismiss();
                    }
                }
                let notice = match result {
                    Ok(draft) => {
                        if current { view.refresh_queue_draft(Some(draft), false, w, cx); }
                        if replay {"Prompt added to this chat’s unsent draft. Nothing was sent."} else {"Excerpt saved to this chat’s draft. Nothing was sent."}
                    }
                    Err(ColdComposerError::Unknown) => {
                        if current { view.refresh_queue_draft(None, false, w, cx); }
                        "The save result is uncertain. Check the saved draft before trying again."
                    }
                    Err(_) => "The chat or draft changed or is unavailable. Review the excerpt again.",
                };
                if view.chat_library.generation == serial { view.chat_library.notice = notice.into(); }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn library_excerpt_preserves_text_and_refuses_duplicate_or_oversized_append() {
    assert_eq!(combined("  draft  ", "item").unwrap(), "  draft  \n\nitem");
    assert_eq!(combined("", "item").unwrap(), "item");
    assert!(combined("old\n\nitem", "item").is_err());
    assert!(combined("item", "item").is_err());
    assert_eq!(combined("the item", "item").unwrap(), "the item\n\nitem");
    assert_eq!(combined("otheritem", "item").unwrap(), "otheritem\n\nitem");
    assert!(combined(&"x".repeat(15996), "🌙").is_ok());
    assert!(combined(&"x".repeat(15997), "🌙").is_err());
    assert!(combined("draft", &"x".repeat(1_000_000)).is_err());
    assert!(combined("draft", "bad\0text").is_err());
}
