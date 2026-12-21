use super::*;
use musebench_core::work::document::js_whitespace;
use sha2::{Digest, Sha256};

fn note_save_key(key: &str, control: bool, alt: bool, shift: bool, platform: bool) -> bool {
    key == "s" && control && !alt && !shift && !platform
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn note_save_shortcut_requires_exact_control_modifier() {
    assert!(note_save_key("s", true, false, false, false));
    assert!(!note_save_key("s", true, false, false, true));
    assert!(!note_save_key("s", true, true, false, false));
    assert!(!note_save_key("s", true, false, true, false));
    assert!(!note_save_key("s", false, false, false, false));
    assert!(!note_save_key("x", true, false, false, false));
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Discard { Note, Comment, All }

#[derive(PartialEq, Eq)]
pub(super) struct DiscardReview {
    target: Discard,
    fingerprint: [u8; 32],
}

fn discard_fingerprint(target: Discard, state: Option<&Value>, fields: [&str; 7]) -> DiscardReview {
    let mut digest = Sha256::new();
    let mut add = |s: &str| { digest.update(s.len().to_le_bytes()); digest.update(s.as_bytes()); };
    if let Some(state) = state {
        add(state["activeId"].as_str().unwrap_or_default());
        add(state["page"]["id"].as_str().unwrap_or_default());
        add(state["snapshot"]["space"]["id"].as_str().unwrap_or_default());
        add(state["snapshot"]["space"]["createdAt"].as_str().unwrap_or_default());
        add(state["snapshot"]["self"]["id"].as_str().unwrap_or_default());
        add(state["snapshot"]["self"]["joinedAt"].as_str().unwrap_or_default());
        add(state["snapshot"]["self"]["role"].as_str().unwrap_or_default());
        add(&state["serial"].to_string());
        add(&state["page"]["revision"].to_string());
        add(if guest_id(state).is_some() { "guest" } else { "local" });
    }
    if target != Discard::Comment { add(fields[0]); add(fields[1]); }
    if target != Discard::Note { add(fields[2]); }
    if target == Discard::All { for field in &fields[3..] { add(field); } }
    DiscardReview { target, fingerprint: digest.finalize().into() }
}
impl DiscardReview {
    pub(super) fn current(ui: &SpacesUi, target: Discard, cx: &App) -> Self {
        // Only the fingerprint is retained, never another copy of private text.
        let title=ui.title.read(cx).value(); let body=ui.body.read(cx).value();
        let comment=ui.comment.read(cx).value(); let name=ui.name.read(cx).value();
        let display=ui.display.read(cx).value(); let description=ui.description.read(cx).value();
        let invitation=ui.share.input.read(cx).value();
        discard_fingerprint(target, ui.state.as_ref(), [title.as_ref(),body.as_ref(),comment.as_ref(),
            name.as_ref(),display.as_ref(),description.as_ref(),invitation.as_ref()])
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn discard_fingerprint_binds_conflict_draft_to_exact_owner_grant_and_text() {
    let mut state=json!({"activeId":"membership","serial":4,"page":{"id":"page"},
        "snapshot":{"space":{"id":"room","createdAt":"created"},
            "self":{"id":"member","joinedAt":"joined","role":"owner"}}});
    let fields=["title","body","comment","","","",""];
    let original=discard_fingerprint(Discard::All,Some(&state),fields);
    assert!(original == discard_fingerprint(Discard::All,Some(&state),fields));
    for pointer in ["/activeId","/page/id","/snapshot/space/id","/snapshot/space/createdAt",
        "/snapshot/self/id","/snapshot/self/joinedAt","/snapshot/self/role"] {
        let mut changed=state.clone(); *changed.pointer_mut(pointer).unwrap()=json!("changed");
        assert!(original != discard_fingerprint(Discard::All,Some(&changed),fields));
    }
    assert!(original != discard_fingerprint(Discard::All,Some(&state),["title","new body","comment","","","",""]));
    state["serial"]=json!(5);
    assert!(original != discard_fingerprint(Discard::All,Some(&state),fields));
    state["serial"]=json!(4);
    state["page"]["revision"]=json!(2);
    assert!(original != discard_fingerprint(Discard::All,Some(&state),fields));
    state["page"]["revision"]=Value::Null;
    state["spaces"]=json!([{ "id":"membership", "guest":true }]);
    assert!(original != discard_fingerprint(Discard::All,Some(&state),fields));
}

impl SpacesUi {
    fn discard_fields(&mut self, target: Discard, w: &mut Window, cx: &mut App) {
        if target != Discard::Comment {
            self.draft_review = None;
            self.forget_open_draft();
            self.saved_revision = self.state.as_ref().and_then(|s| s["page"]["revision"].as_u64());
            if let Some(state) = self.state.as_ref().filter(|s| s["conflict"] == true) {
                self.saved_title = if state["page"]["type"] == "note" {
                    state["page"]["title"].as_str().unwrap_or_default().to_owned()
                } else { String::new() };
                self.saved_body = state["page"]["body"].as_str().unwrap_or_default().to_owned();
            }
            self.title.update(cx, |v, cx| v.set_value(self.saved_title.clone(), w, cx));
            self.body.update(cx, |v, cx| v.set_value(self.saved_body.clone(), w, cx));
        }
        if target != Discard::Note {
            self.forget_comment_draft();
            self.comment.update(cx, |v, cx| v.set_value("", w, cx));
        }
        if target == Discard::All {
            self.name.update(cx, |v, cx| v.set_value("", w, cx));
            self.display.update(cx, |v, cx| v.set_value("", w, cx));
            self.description.update(cx, |v, cx| v.set_value("", w, cx));
            self.share.clear_join(w, cx);
        }
        self.message = match target {
            Discard::Note => "Note draft discarded.",
            Discard::Comment => "Unsent comment discarded.",
            Discard::All => "Current edits discarded. Drafts on other pages are unchanged.",
        }.into();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DraftDisplay { Changes, Saved, Private }

pub(super) struct DraftReview {
    basis: DiscardReview,
    parts: Vec<String>,
    part: usize,
    display: DraftDisplay,
}

impl SpacesUi {
    fn reviewable_note(&self, cx: &App) -> bool {
        !self.unknown && !self.membership_stale && self.note_dirty(cx)
            && self.state.as_ref().is_some_and(|state| {
                state["conflict"] == false && state["page"]["type"] == "note"
                    && state["page"]["id"].is_string() && state["page"]["revision"].is_u64()
                    && state["page"]["title"].is_string() && state["page"]["body"].is_string()
                    && matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor"))
            })
    }

    pub(super) fn active_review(&self, cx: &App) -> Option<&DraftReview> {
        self.draft_review.as_ref().filter(|review| self.reviewable_note(cx)
            && review.basis == DiscardReview::current(self, Discard::Note, cx))
    }

    fn review_private_edits(&mut self, serial: u64, w: &mut Window, cx: &mut App) {
        if self.busy() || self.composing(w,cx) || !self.reviewable_note(cx) { return; }
        let Some(state) = self.state.as_ref().filter(|s| s["serial"] == serial) else { return };
        let (Some(title), Some(body)) = (state["page"]["title"].as_str(), state["page"]["body"].as_str())
            else { return };
        let draft_title = self.title.read(cx).value();
        let draft_body = self.body.read(cx).value();
        let draft_body: &str = draft_body.as_ref();
        let mut review = String::new();
        if title != draft_title.as_ref() {
            review.push_str(&format!("Page title\n- {title}\n+ {draft_title}\n\n"));
        }
        if body != draft_body {
            let diff = similar::TextDiff::configure().timeout(std::time::Duration::from_millis(45))
                .diff_lines(body, draft_body);
            review.push_str("Page text\n");
            review.push_str(&diff.unified_diff().context_radius(2).to_string());
        }
        if review.is_empty() { return; }
        self.draft_review = Some(DraftReview {
            basis: DiscardReview::current(self, Discard::Note, cx),
            parts: comparison::paginate(&review),
            part: 0,
            display: DraftDisplay::Changes,
        });
    }
}

pub(super) trait SpacesNoteEditor: SpacesScreen {
    fn review_note_controls(&self, mut panel: Stateful<Div>, state: &Value, blocked: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let ui = self.spaces_ui();
        if !ui.reviewable_note(cx) { return panel; }
        let Some(serial) = state["serial"].as_u64() else { return panel };
        let Some(review) = ui.active_review(cx) else {
            return panel.child(Button::new("ordinary.spaces.draft.review")
                .label("Compare my draft with the shared page")
                .on_activate(blocked, cx.listener(move |this, _, w, cx| {
                    if this.spaces_blocked() { return; }
                    this.spaces_ui_mut().review_private_edits(serial, w, cx);
                    cx.notify();
                })));
        };
        let revision = state["page"]["revision"].as_u64().unwrap_or_default();
        panel = panel.child(div().id("ordinary.spaces.draft.review.heading").role(Role::Heading)
            .child(format!("Shared revision {revision} and your private draft")));
        let mut choices = div().flex().flex_wrap().gap_2();
        for (id,label,display) in [
            ("ordinary.spaces.draft.changes","Draft changes",DraftDisplay::Changes),
            ("ordinary.spaces.draft.saved","Preview shared page",DraftDisplay::Saved),
            ("ordinary.spaces.draft.private","Preview private draft",DraftDisplay::Private),
        ] {
            choices = choices.child(Button::new(id).label(label).on_activate(blocked || review.display == display,
                cx.listener(move |this, _, _, cx| {
                    if let Some(active) = &mut this.spaces_ui_mut().draft_review {
                        active.display = display;
                    }
                    cx.notify();
                })));
        }
        panel = panel.child(choices);
        match review.display {
            DraftDisplay::Changes => {
                panel = panel.child(format!("− Shared   + Private   ·   Part {} of {}", review.part + 1, review.parts.len()))
                    .child(div().id("ordinary.spaces.draft.review.diff").role(Role::Paragraph)
                        .child(review.parts[review.part].clone()));
                for (id, label, part) in [
                    ("ordinary.spaces.draft.prev", "Previous draft changes", review.part.checked_sub(1)),
                    ("ordinary.spaces.draft.next", "Next draft changes", Some(review.part + 1)),
                ] {
                    if let Some(part) = part.filter(|&p| p < review.parts.len()) {
                        panel = panel.child(Button::new(id).label(label).on_activate(blocked,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(active) = &mut this.spaces_ui_mut().draft_review {
                                    if part < active.parts.len() { active.part = part; }
                                }
                                cx.notify();
                            })));
                    }
                }
            }
            DraftDisplay::Saved => {
                let title = state["page"]["title"].as_str().unwrap_or_default().to_owned();
                let body = state["page"]["body"].as_str().unwrap_or_default().to_owned();
                panel = panel.child(markdown_page::render(state, title.into(), body.into()));
            }
            DraftDisplay::Private => {
                panel = panel.child(markdown_page::render(state, ui.title.read(cx).value(), ui.body.read(cx).value()));
            }
        }
        panel.child(Button::new("ordinary.spaces.draft.review.close").label("Return to draft")
            .on_activate(blocked, cx.listener(|this, _, w, cx| {
                let ui = this.spaces_ui_mut();
                if ui.composing(w,cx) || ui.active_review(cx).is_none() { return; }
                ui.draft_review = None;
                ui.preview_markdown = false;
                ui.body.update(cx,|field,cx| field.focus(w,cx));
                cx.notify();
            })))
    }

    fn save_space_note(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let ui = self.spaces_ui();
        let Some(state) = ui.state.as_ref() else { return; };
        if self.spaces_blocked() || ui.busy() || ui.unknown || ui.membership_stale
            || !matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor"))
            || !ui.note_dirty(cx)
        {return;}
        if ui.composing(w, cx) {
            self.spaces_ui_mut().message = "Finish composing first.".into();
        } else if state["conflict"] == true || ui.note_draft_stale() {
            self.spaces_ui_mut().message = "The shared page changed. Review the latest revision before saving separately.".into();
        } else if state["page"].is_null() && state["snapshot"]["pages"].as_array().is_none_or(|a|a.len() >= 100) {
            self.spaces_ui_mut().message = "This space has reached its 100-page limit.".into();
        } else if state["page"].is_null() || state["page"]["type"] == "note" {
            let title = ui.title.read(cx).value();
            let title = title.trim_matches(js_whitespace);
            let body = ui.body.read(cx).value();
            if title.is_empty() || title.encode_utf16().count() > 160 || body.encode_utf16().count() > 100_000 {
                self.spaces_ui_mut().message = "Use a title of 1–160 characters and up to 100,000 characters of text.".into();
            } else {
                let request = json!({"operation":"savePage", "serial":state["serial"], "pageId":state["page"]["id"],
                    "expectedRevision":ui.saved_revision, "title":title, "body":body.to_string()});
                self.start_spaces(request, Purpose::Save);
            }
        }
        cx.notify();
    }

    fn note_keyboard(&self, panel: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        panel.capture_key_down(cx.listener(|this, event: &KeyDownEvent, w, cx| {
            let key = &event.keystroke;
            if event.is_held || event.prefer_character_input
                || crate::ordinary_startup_view::native_composition()
                || !note_save_key(key.key.as_str(), key.modifiers.control, key.modifiers.alt,
                    key.modifiers.shift, key.modifiers.platform)
            { return; }
            let ui = this.spaces_ui();
            if !ui.title.read(cx).focus_handle(cx).is_focused(w)
                && !ui.body.read(cx).focus_handle(cx).is_focused(w)
            { return; }
            w.prevent_default();
            cx.stop_propagation();
            this.save_space_note(w, cx);
        }))
    }

    fn discard_controls(&self, mut panel: Stateful<Div>, target: Discard, blocked: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let ui = self.spaces_ui();
        let stored = ui.state.as_ref().is_some_and(|s|s["page"]["id"].is_string());
        let (id, label, prompt) = match target {
            Discard::Note if stored => ("ordinary.spaces.reload", "Reload saved page",
                "Discard this note draft and load the latest shared revision? Your comment stays here."),
            Discard::Note => ("ordinary.spaces.new.discard", "Discard new note",
                "Discard the unsaved title and text of this new note?"),
            Discard::Comment => ("ordinary.spaces.comment.discard", "Discard unsent comment",
                "Remove the unsent comment from this page? Your note stays here."),
            Discard::All => ("ordinary.spaces.discard", "Discard Spaces edits",
                "Discard all current fields, including the open note and comment? Drafts on other pages will stay in this window."),
        };
        let confirming = ui.discard_review.as_ref().is_some_and(|review|
            review.target == target && *review == DiscardReview::current(ui, target, cx));
        if confirming {
            panel = panel.child(div().id("ordinary.spaces.discard.question").role(Role::Status).child(prompt))
                .child(Button::new("ordinary.spaces.discard.cancel").label("Keep editing")
                    .on_activate(false, cx.listener(|this,_,_,cx| {
                        this.spaces_ui_mut().discard_review = None;
                        cx.notify();
                    })));
        }
        panel.child(Button::new(id).label(if confirming { "Confirm discard" } else { label })
            .on_activate(blocked, cx.listener(move |this,_,w,cx| {
                let ui = this.spaces_ui_mut();
                if ui.busy() || ui.composing(w, cx) {return;}
                let review = DiscardReview::current(ui, target, cx);
                let needs_confirmation = match target {
                    Discard::Note => ui.note_dirty(cx),
                    Discard::Comment => !ui.comment.read(cx).value().is_empty(),
                    Discard::All => ui.dirty(cx),
                };
                if needs_confirmation && (!confirming || ui.discard_review.as_ref() != Some(&review)) {
                    ui.discard_review = Some(review);
                } else {
                    ui.discard_review = None;
                    if target == Discard::Note && stored {
                        let Some(serial) = ui.state.as_ref().and_then(|s|s["serial"].as_u64()) else {return;};
                        this.start_spaces(json!({"operation":"refresh","serial":serial}), Purpose::Reload);
                    } else {
                        ui.discard_fields(target, w, cx);
                    }
                }
                cx.notify();
            })))
    }
}

impl<T: SpacesScreen> SpacesNoteEditor for T {}
