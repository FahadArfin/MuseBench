struct Reconnect {
    id: String,
    guest: bool,
    page: Option<String>,
    target: Option<drafts::ReconnectTarget>,
}

fn guest_id(state: &Value) -> Option<&str> {
    let id = state["activeId"].as_str()?;
    state["spaces"].as_array()?.iter().any(|r| r["guest"] == true && r["id"] == id).then_some(id)
}

impl SpacesUi {
    fn clear_fenced_draft_review(&mut self) {
        self.fenced_draft_basis = None;
        self.fenced_draft_review = None;
        self.fenced_copy_ready = None;
        self.fenced_draft_until = None;
        self.fenced_draft_epoch = self.fenced_draft_epoch.wrapping_add(1);
        self.fenced_draft_activation = None;
    }
    fn hide_unverified_space(&mut self, window: &mut Window, cx: &mut App) {
        self.hide_unverified_space_inner(window, cx, true);
    }

    fn hide_unverified_space_preserving_drafts(&mut self, window: &mut Window, cx: &mut App) {
        self.hide_unverified_space_inner(window, cx, false);
    }

    fn hide_unverified_space_inner(&mut self, window: &mut Window, cx: &mut App, forget_parked: bool) {
        self.last_synced = None;
        self.membership_stale = true;
        self.restore_candidate = None;
        self.discard_review = None;
        self.draft_review = None;
        self.clear_fenced_draft_review();
        self.comparison = None;
        self.guest_history = GuestHistory::default();
        self.share.reset();
        self.clear_room_filters(window,cx);
        self.clear_comment_jump(window,cx);
        self.show_comments = false;
        self.show_resolved = false;
        self.message = "The saved Spaces memberships changed. Load the list again before continuing.".into();
        // Capture this before clearing the saved baseline: an intentionally
        // empty note still represents an unsaved edit.
        let note_was_dirty = self.note_dirty(cx);
        let Some(state) = self.state.as_mut() else { return; };
        // A failed second reconnect from the library has no active grant
        // to clear. Do not lose the user's already parked edits on retry.
        if !state["snapshot"].is_object() { return; }
        drafts::hide_parked_for_membership(&mut self.note_drafts, &mut self.comment_drafts,
            state, forget_parked);
        self.read_pages.forget_membership(state);
        let guest = guest_id(state).is_some();
        self.reconnect = state["activeId"].as_str().map(|id| Reconnect {
            id: id.to_owned(),
            guest,
            page: state["page"]["id"].as_str().map(str::to_owned),
            target: Some(drafts::ReconnectTarget::capture(state, self.saved_revision, note_was_dirty)),
        });
        state["snapshot"] = Value::Null;
        state["page"] = Value::Null;
        state["history"] = json!([]);
        state["discussion"] = json!({"offset":0,"total":0,"items":[]});
        state["conflict"] = Value::Bool(false);
        self.new_note = false;
        self.show_history = false;
        self.preview_markdown = false;
        // Keep only edits the user can copy or explicitly park. No automatic
        // resend, and no unedited title/body left in editor controls.
        if !self.note_dirty(cx) {
            self.title.update(cx, |v,cx| v.set_value("",window,cx));
            self.body.update(cx, |v,cx| v.set_value("",window,cx));
        }
        self.saved_revision = None;
        self.saved_title.clear();
        self.saved_body.clear();
        self.message = if guest {
            "Guest access could not be verified. The host may be offline or your access may have changed. Shared content is hidden."
        } else {
            "Local membership could not be verified. Shared content is hidden until you reopen this space."
        }.into();
    }

    fn observe_reconnect(&mut self, state: &Value, purpose: Purpose) {
        let Some(retry) = &self.reconnect else { return; };
        let listed = state["spaces"].as_array().is_some_and(|rows| rows.iter()
            .any(|r| (r["guest"] == true) == retry.guest && r["id"] == retry.id));
        let reopened = state["activeId"] == retry.id && state["snapshot"].is_object()
            && guest_id(state).is_some() == retry.guest;
        if !listed || matches!(purpose, Purpose::Create | Purpose::Join)
            || purpose == Purpose::Select && !reopened
            || reopened
                && (state["page"].is_object() || !state["snapshot"]["pages"].as_array()
                    .is_some_and(|pages| pages.iter().any(|p| p["id"].as_str() == retry.page.as_deref())))
        {
            self.reconnect = None;
        }
    }
}

fn reconnect_banner<T: SpacesScreen>(
    this: &T, mut panel: Stateful<Div>, busy: bool, cx: &mut Context<T>,
) -> Stateful<Div> {
    let ui = this.spaces_ui();
    let (Some(retry), Some(state)) = (&ui.reconnect, &ui.state) else { return panel; };
    if ui.unknown {
        if !ui.has_fenced_drafts() { return panel; }
        let guest = retry.guest;
        let id = retry.id.clone();
        let Some(serial) = state["serial"].as_u64() else { return panel; };
        panel = panel.child("The previous operation has an unknown outcome and remains blocked. Verify access to review parked drafts. No operation will be retried.")
            .child(Button::new("ordinary.spaces.fenced-drafts.verify").label("Verify access and review parked drafts")
                .on_activate(this.spaces_blocked() || ui.busy(), cx.listener(move |this,_,window,cx| {
                    if this.spaces_blocked() || !window.is_visible() || !window.is_window_active() { return; }
                    let (ui, actor) = this.spaces_parts();
                    if !ui.unknown || !ui.membership_stale || ui.busy()
                        || ui.reconnect.as_ref().is_none_or(|r| r.guest != guest || r.id != id)
                        || ui.state.as_ref().is_none_or(|s| s["serial"] != serial) { return; }
                    let Some(basis) = ui.parked_draft_review() else { return; };
                    let ticket = if guest { actor.check_fenced_guest_access(id.clone(), serial) }
                        else { actor.check_fenced_local_access(id.clone(), serial) };
                    ui.clear_fenced_draft_review();
                    if let Some(ticket) = ticket {
                        ui.fenced_draft_basis = Some(basis);
                        ui.fenced_draft_until = Some(std::time::Instant::now() + std::time::Duration::from_secs(60));
                        ui.ticket = Some((Purpose::ReviewFencedDrafts, ticket));
                        let epoch = ui.fenced_draft_epoch;
                        let activation = cx.observe_window_activation(window, |this, window, cx| {
                            if !window.is_window_active() {
                                this.spaces_ui_mut().clear_fenced_draft_review();
                                cx.notify();
                            }
                        });
                        this.spaces_ui_mut().fenced_draft_activation = Some(activation);
                        cx.spawn(async move |view, cx| {
                            loop {
                                cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
                                if !matches!(view.update(cx, |this, cx| {
                                    let blocked = this.spaces_blocked();
                                    let ui = this.spaces_ui_mut();
                                    if ui.fenced_draft_epoch != epoch { return false; }
                                    if blocked || ui.fenced_draft_until.is_none_or(|until| std::time::Instant::now() >= until) {
                                        ui.clear_fenced_draft_review();
                                        cx.notify();
                                        return false;
                                    }
                                    true
                                }), Ok(true)) { break; }
                            }
                        }).detach();
                    } else { ui.message = "Access review is unavailable.".into(); }
                    cx.notify();
                })));
        if let Some(basis) = ui.fenced_draft_review.filter(|basis| Some(*basis) == ui.parked_draft_review()
            && ui.fenced_draft_until.is_some_and(|until| std::time::Instant::now() < until)) {
            if let Some(text) = ui.fenced_draft_preview() {
                panel = panel.child(div().id("ordinary.spaces.fenced-drafts.review").role(Role::Group)
                    .child("Private parked drafts — copy before closing this window.")
                    .child(text))
                    .child(Button::new("ordinary.spaces.fenced-drafts.copy").label(if ui.fenced_copy_ready == Some(basis) { "Copy verified drafts" } else { "Verify access before copying" })
                        .on_activate(this.spaces_blocked() || ui.busy(), cx.listener(move |this,_,window,cx| {
                            let ui = this.spaces_ui();
                            if this.spaces_blocked() || !window.is_visible() || !window.is_window_active()
                                || ui.busy() || !ui.unknown || !ui.membership_stale
                                || ui.fenced_draft_review != Some(basis) || ui.parked_draft_review() != Some(basis)
                                || ui.fenced_draft_until.is_none_or(|until| std::time::Instant::now() >= until)
                                || ui.composing(window,cx) { return; }
                            if ui.fenced_copy_ready == Some(basis) {
                                let Some(text) = ui.fenced_draft_text() else { return; };
                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                                let ui = this.spaces_ui_mut();
                                ui.fenced_copy_ready = None;
                                ui.message = "Reviewed parked drafts copied to the system clipboard.".into();
                                cx.notify();
                                return;
                            }
                            let Some(retry) = ui.reconnect.as_ref() else { return; };
                            let id = retry.id.clone();
                            let guest = retry.guest;
                            let Some(serial) = ui.state.as_ref().and_then(|s| s["serial"].as_u64()) else { return; };
                            let (ui, actor) = this.spaces_parts();
                            let ticket = if guest { actor.check_fenced_guest_access(id, serial) }
                                else { actor.check_fenced_local_access(id, serial) };
                            if let Some(ticket) = ticket {
                                ui.fenced_draft_basis = Some(basis);
                                ui.ticket = Some((Purpose::CopyFencedDrafts, ticket));
                            } else { ui.message = "Access review is unavailable.".into(); }
                            cx.notify();
                        })));
            }
        }
        return panel;
    }
    if ui.share.join.is_some() { return panel; }
    let Some(saved) = state["spaces"].as_array().and_then(|rows| rows.iter()
        .find(|r| r["id"] == retry.id && (r["guest"] == true) == retry.guest)) else { return panel; };
    let id = retry.id.clone();
    let guest = retry.guest;
    let serial = state["serial"].clone();
    let name = saved["name"].as_str().unwrap_or("this space");
    if ui.membership_stale {
        let edited = ui.note_dirty(cx) || !ui.comment.read(cx).value().is_empty();
        if edited {
            panel = panel.child("Unsent edits can stay in this window until you reopen the same membership and page. If you might lose access, copy your text before continuing.");
        }
        return panel.child(Button::new("ordinary.spaces.reconnect.list")
            .label(if edited { "Keep edits and reload memberships" } else { "Reload memberships to reconnect" })
            .on_activate(busy || ui.space_form_dirty(cx), cx.listener(move |this, _, w, cx| {
                let ui = this.spaces_ui_mut();
                if ui.reconnect.as_ref().is_none_or(|r|r.id != id || r.guest != guest) || ui.busy()
                    || !ui.membership_stale || ui.composing(w, cx) { return; }
                if ui.dirty(cx) && !ui.park_for_reconnect(w, cx) { cx.notify(); return; }
                this.start_spaces(json!({"operation":"list"}), Purpose::List);
                cx.notify();
            })));
    }
    let open = state["activeId"] == id && guest_id(state).is_some() == guest && state["snapshot"].is_object();
    let page = retry.page.clone().filter(|_| open);
    let label = if let Some(id) = &page {
        let Some(entry) = state["snapshot"]["pages"].as_array().and_then(|rows| rows.iter()
            .find(|p| p["id"] == *id)) else { return panel; };
        format!("Reopen {}", entry["title"].as_str().unwrap_or("previous page"))
    } else if guest {
        format!("Review the host to reconnect to {name}")
    } else {
        format!("Reopen local space · {name}")
    };
    panel.child(Button::new("ordinary.spaces.reconnect.review").label(label)
        .on_activate(busy || ui.dirty(cx), cx.listener(move |this,_,w,cx| {
            let ui = this.spaces_ui();
            if ui.membership_stale || ui.busy() || ui.dirty(cx) || ui.composing(w,cx)
                || ui.reconnect.as_ref().is_none_or(|r| r.id != id || r.guest != guest)
                || ui.state.as_ref().is_none_or(|s| s["serial"] != serial)
            { return; }
            if let Some(page) = &page {
                let Some(view) = ui.state.as_ref().filter(|s| s["activeId"] == id
                    && guest_id(s).is_some() == guest) else { return; };
                let Some(row) = view["snapshot"]["pages"].as_array()
                    .and_then(|rows| rows.iter().find(|r| r["id"] == *page)) else { return; };
                if row["type"] == "artifact" {
                    let revision = row["revision"].clone();
                    this.start_spaces(json!({"operation":"readArtifact","serial":serial,
                        "pageId":page,"expectedRevision":revision}), Purpose::Artifact);
                } else {
                    this.start_spaces(json!({"operation":"openPage","serial":serial,"pageId":page}), Purpose::Open);
                }
            } else if guest {
                this.start_spaces(json!({"operation":"reviewGuest","serial":serial,"id":id}), Purpose::ReviewGuest);
            } else if serial == 0 && ui.state.as_ref().is_some_and(|s|s["activeId"] == id) {
                this.start_spaces(json!({"operation":"refresh","serial":serial}), Purpose::Refresh);
            } else {
                this.start_spaces(json!({"operation":"select","serial":serial,"id":id}), Purpose::Select);
            }
            cx.notify();
        })))
}
