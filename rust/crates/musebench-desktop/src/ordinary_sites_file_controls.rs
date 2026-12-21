use super::*;
use super::file_buffers::{SaveShortcut, SourceAction};

#[path="ordinary_sites_a11y.rs"] mod a11y;
use sha2::{Digest, Sha256};

fn checked_source_save(
    buffers: &mut file_buffers::Buffers,
    visible: &str,
    replace: bool,
) -> Result<String, &'static str> {
    let text = buffers.save_text(visible, replace)?;
    if text.starts_with('\u{feff}')
        || text.bytes().any(|b| matches!(b, 0..=8 | 11..=12 | 14..=31 | 127))
    {
        return Err("Remove the leading byte-order mark or unsupported control characters, then save again. Your edits are still here.");
    }
    Ok(text)
}

#[cfg(test)]
mod source_save_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn rejected_control_keeps_unicode_edits_through_paging_and_correction() {
        let mut buffers = file_buffers::Buffers::default();
        let original = format!("{}é中", "a".repeat(24 * 1024 - 3));
        let first = buffers.open("site", "index.html", original, "hash".into(), false);
        let edited = format!("{first}\u{1}");
        assert!(checked_source_save(&mut buffers, &edited, false).is_err());
        assert!(buffers.full().unwrap().contains('\u{1}'));
        let next = buffers.page(&edited, true).unwrap();
        let previous = buffers.page(&next, false).unwrap();
        let corrected = previous.replace('\u{1}', "");
        let saved = checked_source_save(&mut buffers, &corrected, false).unwrap();
        assert!(saved.ends_with("é中"));
        assert!(!saved.contains('\u{1}'));
    }

    #[::core::prelude::v1::test]
    fn rejected_bom_remains_in_unsaved_buffer() {
        let mut buffers = file_buffers::Buffers::default();
        let page = buffers.open("site", "index.html", "ok".into(), "hash".into(), false);
        let edited = format!("\u{feff}{page}");
        assert!(checked_source_save(&mut buffers, &edited, false).is_err());
        assert_eq!(buffers.full(), Some(edited.as_str()));
    }
}

struct AccessibilityReview {
    owner: SourceOwner,
    file: String,
    hash: [u8; 32],
    report: a11y::Report,
}

struct PendingReplacement {
    owner: SourceOwner,
    file: String,
    review: file_buffers::ReplacementReview,
}

pub(super) struct Search {
    pending: Option<std::rc::Rc<PendingReplacement>>,
    accessibility: Option<AccessibilityReview>,
    open: bool,
    query: Entity<InputState>,
    replacement: Entity<InputState>,
    status: String,
}
impl Search {
    pub(super) fn show_match(&mut self, query: String, status: String, w: &mut Window, cx: &mut App) {
        self.pending = None;
        self.query.update(cx, |i,cx| i.set_value(query,w,cx));
        self.replacement.update(cx, |i,cx| i.set_value("",w,cx));
        self.status = status;
        self.open = true;
    }

    pub(super) fn new(w: &mut Window, cx: &mut App) -> Self {
        Self {
            pending: None, accessibility: None, open: false, status: String::new(),
            query: cx.new(|cx| InputState::new(w, cx).placeholder("Exact text")
                .validate(|s,_|s.len() <= 4096)),
            replacement: cx.new(|cx| InputState::new(w, cx).placeholder("Replacement text")
                .validate(|s,_|s.len() <= 4096)),
        }
    }
    fn focus_query(&mut self, source: &Entity<TextareaState>, w: &mut Window, cx: &mut App) {
        if !self.open {
            self.open = true;
            let selected = source.read(cx).selected_text().to_string();
            if !selected.is_empty() && selected.len() <= 4096 && !selected.contains(['\r','\n']) {
                self.query.update(cx, |field, cx| field.set_value(selected, w, cx));
            }
        }
        self.query.update(cx, |field, cx| field.focus(w, cx));
    }

    pub(super) fn composing(&self, w: &mut Window, cx: &mut App) -> bool {
        self.open && (self.query.update(cx,|i,cx|i.marked_text_range(w,cx).is_some())
            || self.replacement.update(cx,|i,cx|i.marked_text_range(w,cx).is_some()))
    }
    pub(super) fn clear(&mut self, w: &mut Window, cx: &mut App) {
        if self.open {
            self.query.update(cx, |i,cx| i.set_value("",w,cx));
            self.replacement.update(cx, |i,cx| i.set_value("",w,cx));
        }
        self.pending = None;
        self.accessibility = None;
        self.open = false;
        self.status.clear();
    }
}

pub(super) trait LocalFileControls: SitesScreen {
    fn reload_local_source(&mut self, discard: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.site_actions_blocked() || self.preview_active() { return; }
        let (state,actor) = self.site_request_parts();
        if !state.local_editor || state.busy() || state.unknown || state.other_edits(cx)
            || state.composing(w,cx) || discard != state.managing_file() { return; }
        if discard {
            if !state.source_form.as_ref().is_some_and(|form|form.discarding(state,cx)) { return; }
        } else if state.buffers.can_park(state.text.read(cx).value().as_ref()).is_err() { return; }
        let Some(owner) = state.source_owner() else { return; };
        let Some(file) = state.file.clone() else { return; };
        match actor.refresh_editor(owner.id.clone(),file.clone()) {
            Ok(ticket) => state.ticket = Some((Purpose::Reopen { owner,file,discard },ticket)),
            Err(_) => state.message = "The saved source is unavailable. Your edits were kept.".into(),
        }
        cx.notify();
    }
    fn search_source(&mut self, command: SourceAction, w: &mut Window, cx: &mut Context<Self>) {
        if self.site_actions_blocked() || self.preview_active() { return; }
        let site = self.site_state_mut();
        if site.busy() || site.unknown || !site.source_search.open || site.composing(w,cx) { return; }
        if !site.local_editor || site.managing_file() { return; }
        site.source_search.pending = None;
        let active = site.text.read(cx);
        let query = site.source_search.query.read(cx).value();
        let replacement = site.source_search.replacement.read(cx).value();
        if matches!(command, SourceAction::ReplaceAll) {
            let (Some(owner), Some(file)) = (site.source_owner(), site.file.clone()) else { return };
            match site.buffers.review_replacements(active.value().as_ref(), query.as_ref(), replacement.as_ref()) {
                Ok(review) => {
                    site.source_search.pending = Some(std::rc::Rc::new(PendingReplacement { owner, file, review }));
                    site.source_search.status.clear();
                }
                Err(reason) => site.source_search.status = reason.into(),
            }
            cx.notify();
            return;
        }
        let result = site.buffers.search(
            active.value().as_ref(), active.selected_range(), query.as_ref(), replacement.as_ref(), command,
        );
        self.finish_source_search(result, w, cx);
    }

    fn finish_source_search(&mut self, result: Result<file_buffers::SourceHit, &'static str>, w: &mut Window, cx: &mut Context<Self>) {
        let site = self.site_state_mut();
        match result {
            Ok(hit) => {
                site.saved = hit.page.clone();
                site.text.update(cx,|input,cx| {
                    input.set_value(hit.page,w,cx);
                    input.focus(w,cx);
                    input.set_selected_range(hit.selection,cx);
                });
                site.source_search.status = hit.status;
            }
            Err(reason) => site.source_search.status = reason.into(),
        }
        cx.notify();
    }
    fn source_search_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let site = self.site_state();
        let search = &site.source_search;
        let mut panel = div().flex().flex_col().gap_1().child(
            Button::new("ordinary.sites.find")
                .label(if search.open { "Close file search" } else { "Find and replace in file" })
                .on_activate(disabled,cx.listener(|this,_,window,cx| {
                    if this.site_actions_blocked() || this.preview_active() { return; }
                    let site = this.site_state_mut();
                    if site.busy() || site.unknown || site.composing(window,cx) { return; }
                    if site.source_search.open {
                        site.source_search.clear(window,cx);
                    } else {
                        site.source_search.focus_query(&site.text, window, cx);
                    }
                    cx.notify();
                })));
        if !search.open { return panel; }
        panel = panel.child(Input::new(&search.query).aria_label("Find in the full source file").disabled(disabled))
            .child(Input::new(&search.replacement).aria_label("Replace in the source draft").disabled(disabled));
        let mut actions = div().flex().flex_wrap().gap_1();
        for (id, label, command) in [
            ("ordinary.sites.find.previous", "Find previous", SourceAction::Previous),
            ("ordinary.sites.find.next", "Find next", SourceAction::Next),
            ("ordinary.sites.find.replace", "Replace selection", SourceAction::Replace),
            ("ordinary.sites.find.all", "Review all replacements", SourceAction::ReplaceAll),
            ("ordinary.sites.find.undo", "Undo last replacement", SourceAction::Undo),
        ] {
            if matches!(command, SourceAction::Replace) {
                // Rope clones share their tree. The text is compared only if the
                // action is invoked, never materialized or scanned during render.
                let owner=site.source_owner(); let file=site.file.clone();
                let editor=site.text.entity_id(); let bounds=site.buffers.bounds();
                let identity=site.buffers.active_identity();
                let source=site.text.read(cx).text().clone();
                let selection=site.text.read(cx).selected_range();
                let query=site.source_search.query.read(cx).value();
                let replacement=site.source_search.replacement.read(cx).value();
                actions = actions.child(Button::new(id).label(label).on_activate(disabled,
                    cx.listener(move |this,_,w,cx| {
                        if this.site_actions_blocked() || this.preview_active() { return; }
                        let site=this.site_state();
                        let input=site.text.read(cx);
                        if owner.is_none() || site.source_owner()!=owner || site.file!=file
                            || site.text.entity_id()!=editor
                            || identity.as_ref().is_none_or(|expected|!site.buffers.is_active_identity(expected))
                            || site.buffers.bounds()!=bounds || input.text()!=&source
                            || input.selected_range()!=selection
                            || site.source_search.query.read(cx).value()!=query
                            || site.source_search.replacement.read(cx).value()!=replacement { return; }
                        this.search_source(command,w,cx);
                    })));
            } else if matches!(command, SourceAction::Undo) {
                // A queued click from an earlier file or page must not undo a
                // replacement in the newly selected draft.
                let owner=site.source_owner(); let file=site.file.clone();
                let editor=site.text.entity_id(); let bounds=site.buffers.bounds();
                let identity=site.buffers.active_identity();
                let source=site.text.read(cx).text().clone();
                let selection=site.text.read(cx).selected_range();
                actions = actions.child(Button::new(id).label(label)
                    .on_activate(disabled || !site.buffers.replacement_available(), cx.listener(move |this,_,w,cx| {
                        if this.site_actions_blocked() || this.preview_active() { return; }
                        let site=this.site_state(); let input=site.text.read(cx);
                        if owner.is_none() || site.source_owner()!=owner || site.file!=file
                            || site.text.entity_id()!=editor
                            || identity.as_ref().is_none_or(|expected|!site.buffers.is_active_identity(expected))
                            || site.buffers.bounds()!=bounds || input.text()!=&source
                            || input.selected_range()!=selection { return; }
                        this.search_source(command,w,cx);
                    })));
            } else {
                actions = actions.child(Button::new(id).label(label)
                    .on_activate(disabled, cx.listener(move |this,_,w,cx| this.search_source(command,w,cx))));
            }
        }
        panel = panel.child(actions);
        if let Some(pending) = &search.pending {
            let review = &pending.review;
            let scope = format!("{} · {} replacements in the full draft · {} outside this page · {} bytes after",
                visible_source_path(&pending.file), review.count, review.outside, review.bytes);
            panel = panel.child(div().id("ordinary.sites.find.summary").role(Role::Status)
                .aria_label(scope.clone()).child(scope))
                .child(review.change())
                .child("Examples show the result. Only this draft will change. Save separately to update local files.");
            for sample in &review.examples {
                panel = panel.child(div().text_sm().child(sample.clone()));
            }
            let mut choices = div().flex().flex_wrap().gap_1();
            for (id, label, apply) in [
                ("ordinary.sites.find.apply", "Replace all in draft", true),
                ("ordinary.sites.find.cancel", "Cancel replacements", false),
            ] {
                let expected = pending.clone();
                choices = choices.child(Button::new(id).label(label).on_activate(disabled,
                    cx.listener(move |this, _, w, cx| {
                        if this.site_actions_blocked() || this.preview_active() { return; }
                        let site = this.site_state_mut();
                        if !site.local_editor || site.busy() || site.unknown || site.managing_file()
                            || !site.source_search.open || site.composing(w, cx)
                            || !site.source_search.pending.as_ref().is_some_and(|p| std::rc::Rc::ptr_eq(p, &expected))
                        { return; }
                        site.source_search.pending = None;
                        if !apply {
                            site.source_search.status = "Replacements cancelled.".into();
                            cx.notify();
                            return;
                        }
                        if site.source_owner().as_ref() != Some(&expected.owner) || site.file.as_ref() != Some(&expected.file) {
                            site.source_search.status = "The file changed. Review the replacements again.".into();
                            cx.notify();
                            return;
                        }
                        let result = site.buffers.apply_reviewed_replacements(
                            site.text.read(cx).value().as_ref(), site.source_search.query.read(cx).value().as_ref(),
                            site.source_search.replacement.read(cx).value().as_ref(), &expected.review,
                        );
                        this.finish_source_search(result, w, cx);
                    })));
            }
            panel = panel.child(choices);
        }
        if !search.status.is_empty() {
            panel = panel.child(div().id("ordinary.sites.find.status").role(Role::Status)
                .aria_label(search.status.clone()).child(search.status.clone()));
        }
        panel
    }
    fn local_page(&mut self, forward: bool, w: &mut Window, cx: &mut Context<Self>) {
        let state = self.site_state_mut();
        if state.busy() || state.composing(w, cx) {
            return;
        }
        let value = state.text.read(cx).value().to_string();
        match state.buffers.page(&value, forward) {
            Ok(page) => {
                state.source_search.pending = None;
                state.source_search.status.clear();
                state.saved = page.clone();
                state
                    .text
                    .update(cx, |field, cx| field.set_value(page, w, cx));
            }
            Err(e) => {
                state.message = e.into();
            }
        }
        cx.notify();
    }
    fn local_save(&mut self, replace: bool, w: &mut Window, cx: &mut Context<Self>) {
        if self.site_actions_blocked() || self.preview_active() {
            return;
        }
        let state = self.site_state_mut();
        if state.busy() || state.unknown || state.metadata_dirty(cx) || state.composing(w, cx) {
            return;
        }
        let Some(owner) = state.source_owner() else {
            return;
        };
        let Some(file) = state.file.clone() else {
            return;
        };
        let visible = state.text.read(cx).value().to_string();
        let text = match checked_source_save(&mut state.buffers, &visible, replace) {
            Ok(s) => s,
            Err(e) => {
                state.message = e.into();
                cx.notify();
                return;
            }
        };
        self.start_site(json!({"operation":"save","revision":owner.revision,"id":owner.id,"draftHash":owner.draft_hash,"file":file,"text":text}),Purpose::Save);
        cx.notify();
    }
    fn parked_file_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let state = self.site_state();
        let mut panel = div().flex().flex_col().gap_1().child("Other unsaved files");
        for (index, (site, file, confirm)) in state.buffers.parked_files().enumerate() {
            let title = state
                .items
                .iter()
                .find(|i| &i.id == site)
                .map_or(site.as_str(), |i| i.title.as_str());
            let target = format!("{title} · {}", visible_source_path(file));
            if let (Some(Some(revision)), Some(item)) =
                (&state.revision, state.items.iter().find(|i| &i.id==site))
            {
                let owner = SourceOwner { id:site.clone(), draft_hash:item.draft_hash.clone(), revision:revision.clone() };
                let path = file.clone();
                panel = panel.child(Button::new(SharedString::from(format!("ordinary.sites.resume.{index}")))
                    .label(format!("Continue editing · {target}"))
                    .on_activate(disabled || state.switch_blocked(cx), cx.listener(move |this,_,window,cx| {
                        if !this.can_change_site_source(window,cx) { return; }
                        let state = this.site_state();
                        if state.listed_source_current(&owner)
                            && state.buffers.parked_files().any(|(id,file,_)| id==&owner.id && file==&path) {
                            this.start_site(json!({"operation":"resumeBuffer","id":owner.id,
                                "revision":owner.revision,"draftHash":owner.draft_hash,"file":path}),
                                Purpose::ResumeBuffer{owner:owner.clone(),file:path.clone()});
                            cx.notify();
                        }
                    })));
            }
            let label = if confirm {
                format!("Confirm discard · {target}")
            } else {
                format!("Discard edit · {target}")
            };
            let site = site.clone();
            let file = file.clone();
            panel = panel.child(
                Button::new(SharedString::from(format!("ordinary.sites.parked.{index}")))
                    .label(label)
                    .on_activate(
                        disabled,
                        cx.listener(move |this, _, _, cx| {
                            this.site_state_mut()
                                .buffers
                                .discard_parked(site.clone(), file.clone());
                            cx.notify();
                        }),
                    ),
            );
        }
        panel
    }
    fn source_shortcut(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = &event.keystroke;
        let mods = &key.modifiers;
        if event.prefer_character_input || mods.alt || mods.platform
            || !w.is_window_active() || self.site_actions_blocked() || self.preview_active()
        {
            return;
        }
        let search_next = !mods.control && key.key == "f3";
        if !search_next && !(mods.control && !mods.shift && matches!(key.key.as_str(), "s" | "f")) {
            return;
        }
        let state = self.site_state_mut();
        if !state.local_editor || state.managing_file() || state.busy() || state.unknown
            || state.file.is_none() || state.source_owner().is_none()
            || !state.text.read(cx).focus_handle(cx).is_focused(w)
                && !(state.source_search.open && state.source_search.query.read(cx).focus_handle(cx).is_focused(w))
            || crate::ordinary_startup_view::native_composition() || state.composing(w, cx)
        {
            return;
        }
        w.prevent_default();
        cx.stop_propagation();
        if event.is_held { return; }
        if search_next && state.source_search.open {
            self.search_source(if mods.shift { SourceAction::Previous } else { SourceAction::Next }, w, cx);
            return;
        }
        if key.key != "s" {
            state.source_search.focus_query(&state.text, w, cx);
        } else if state.metadata_dirty(cx) {
            state.message = "Save or discard the site details before saving this file.".into();
        } else {
            let visible = state.text.read(cx).value();
            match state.buffers.save_shortcut(visible.as_ref()) {
                SaveShortcut::Clean => return,
                SaveShortcut::Save => return self.local_save(false, w, cx),
                SaveShortcut::Review => state.message =
                    "Review the newer saved file below. Only the replacement button can overwrite it.".into(),
                SaveShortcut::Reload => state.message =
                    "Reload the saved file and keep your edits before saving.".into(),
            }
        }
        cx.notify();
    }

    fn local_file_controls(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let state = self.site_state();
        let Some(file) = state.file.as_ref() else {
            return div();
        };
        let disabled = busy || self.preview_active();
        let display = visible_source_path(file);
        let label = match file.as_str() {
            "index.html" => "Site HTML source".into(),
            "styles.css" => "Site CSS source".into(),
            _ => format!("Site source {display}"),
        };
        let dirty = state.source_edited(cx);
        let status = if dirty { "Unsaved edits" } else { "Saved" };
        let expected = state.source_owner();
        let path = file.clone();
        let mut area = div()
            .id("ordinary.sites.local-editor")
            .capture_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
                if this.site_actions_blocked() || this.site_state().source_owner() != expected
                    || this.site_state().file.as_ref() != Some(&path)
                {
                    return;
                }
                this.source_shortcut(event, w, cx);
            }))
            .flex()
            .flex_col()
            .gap_2()
            .child(format!("Source file · {display} · {status}"))
            .child(div().text_sm().child("Ctrl+S saves locally · Ctrl+F finds text · F3 or Shift+F3 moves between matches"))
            .child(source_form::buttons(self,disabled,cx))
            .child(self.source_search_controls(disabled,cx))
            .child(
                Textarea::new(&state.text)
                    .aria_label(label)
                    .disabled(disabled),
            );
        if file.rsplit_once('.').is_some_and(|(_,ext)|ext.eq_ignore_ascii_case("html") || ext.eq_ignore_ascii_case("htm")) {
            let owner = state.source_owner();
            let selected = file.clone();
            let blocked = disabled || state.unknown || state.selected_dirty(cx) || state.buffers.stale() || state.buffers.conflict();
            area = area.child(Button::new("ordinary.sites.accessibility.review").label("Check loaded saved HTML accessibility hints")
                .on_activate(blocked,cx.listener(move |this,_,window,cx| {
                    if !this.can_change_site_source(window,cx) { return; }
                    let site=this.site_state_mut();
                    if site.source_owner()!=owner || site.file.as_ref()!=Some(&selected) || site.selected_dirty(cx)
                        || site.unknown || site.buffers.stale() || site.buffers.conflict() {return;}
                    let Some(saved)=site.buffers.saved_source() else {return;};
                    let hash: [u8;32]=Sha256::digest(saved.as_bytes()).into();
                    let Some(report)=a11y::inspect(saved) else {
                        site.source_search.accessibility=None;
                        site.message="This saved HTML exceeds the 256 KiB check limit.".into();cx.notify();return;
                    };
                    let Some(owner)=owner.clone() else {return;};
                    site.source_search.accessibility=Some(AccessibilityReview {owner,file:selected.clone(),hash,report});
                    site.message="Saved HTML check complete.".into();cx.notify();
                })));
            if !blocked {
                if let (Some(owner),Some(saved),Some(review))=(state.source_owner(),state.buffers.saved_source(),state.source_search.accessibility.as_ref()) {
                    let hash: [u8;32]=Sha256::digest(saved.as_bytes()).into();
                    if review.owner==owner && review.file==*file && review.hash==hash {
                        let report=&review.report;
                        let summary=format!("{} image elements without an alt attribute.",report.missing_alt);
                        let mut result=div().id("ordinary.sites.accessibility.result").role(Role::Group).aria_label("Saved HTML check")
                            .child(summary).child(if report.has_language { "A non-empty document language attribute was found." } else { "No non-empty language attribute was found on an HTML element." })
                            .child(if report.has_title { "Non-empty title element text was found." } else { "No non-empty title element text was found." })
                            .child(format!("{} repeated non-empty IDs found.",report.duplicate_ids))
                            .child("This checks the last loaded saved HTML, not changes made elsewhere after loading. Syntactic hints only; it does not verify language correctness, accessible names, rendered accessibility, or conformance. Empty alt attributes are not flagged. Script-generated content is not checked.");
                        for (index,line) in report.lines.iter().enumerate() {
                            result=result.child(div().id(SharedString::from(format!("ordinary.sites.accessibility.line.{index}")))
                                .role(Role::Label).child(format!("Image near line {line}: no alt attribute")));
                        }
                        if report.missing_alt > report.lines.len() {result=result.child(format!("{} more not shown.",report.missing_alt-report.lines.len()));}
                        for (index,line) in report.duplicate_lines.iter().enumerate() {
                            result=result.child(div().id(SharedString::from(format!("ordinary.sites.accessibility.duplicate.{index}")))
                                .role(Role::Label).child(format!("Repeated ID near line {line}")));
                        }
                        if report.duplicate_ids > report.duplicate_lines.len() {result=result.child(format!("{} more repeated IDs not shown.",report.duplicate_ids-report.duplicate_lines.len()));}
                        if report.id_limit_reached {result=result.child("ID tracking limit reached; duplicate results may be incomplete.");}
                        if report.parse_errors {result=result.child("HTML tokenization reported errors or unsupported content; results may be incomplete.");}
                        area=area.child(result);
                    }
                }
            }
        }
        if let Some((start, end, total)) =
            state.buffers.bounds().filter(|(s, e, t)| *s > 0 || *e < *t)
        {
            area = area
                .child(format!("Showing bytes {}–{} of {total}", start + 1, end))
                .child(
                    Button::new("ordinary.sites.source.previous")
                        .label("Previous source page")
                        .on_activate(
                            disabled || start == 0,
                            cx.listener(|this, _, w, cx| this.local_page(false, w, cx)),
                        ),
                )
                .child(
                    Button::new("ordinary.sites.source.next")
                        .label("Next source page")
                        .on_activate(
                            disabled || end == total,
                            cx.listener(|this, _, w, cx| this.local_page(true, w, cx)),
                        ),
                );
        }
        if let Err(message) = state.buffers.can_park(state.text.read(cx).value().as_ref()) {
            area = area.child(message);
        }
        if state.buffers.stale() {
            area = area.child("The saved file changed. Reload it to compare your edits.");
        } else if state.buffers.conflict() && dirty {
            if let Some((old, new, text)) = state.buffers.conflict_details() {
                area = area
                    .child(format!("Starting SHA-1 · {old}"))
                    .child(format!("Current saved SHA-1 · {new}"))
                    .child("Current saved file")
                    .child(text.to_owned())
                    .child(
                        Button::new("ordinary.sites.source.confirm")
                            .label("Replace newer file with my edits")
                            .on_activate(
                                disabled,
                                cx.listener(|this, _, w, cx| this.local_save(true, w, cx)),
                            ),
                    );
                if let Some((start, end, total)) = state
                    .buffers
                    .review_bounds()
                    .filter(|(s, e, t)| *s > 0 || *e < *t)
                {
                    area = area
                        .child(format!("Saved bytes {}–{} of {total}", start + 1, end))
                        .child(
                            Button::new("ordinary.sites.review.previous")
                                .label("Previous saved page")
                                .on_activate(
                                    disabled || start == 0,
                                    cx.listener(|this, _, _, cx| {
                                        this.site_state_mut().buffers.move_review(false);
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            Button::new("ordinary.sites.review.next")
                                .label("Next saved page")
                                .on_activate(
                                    disabled || end == total,
                                    cx.listener(|this, _, _, cx| {
                                        this.site_state_mut().buffers.move_review(true);
                                        cx.notify();
                                    }),
                                ),
                        );
                }
            } else {
                area = area
                    .child("This file changed since you started editing it.")
                    .child(
                        Button::new("ordinary.sites.source.review")
                            .label("Review newer saved file")
                            .on_activate(
                                disabled,
                                cx.listener(|this, _, _, cx| {
                                    this.site_state_mut().buffers.review();
                                    cx.notify();
                                }),
                            ),
                    );
            }
        } else {
            area = area.child(
                Button::new("ordinary.sites.save")
                    .label("Save local source")
                    .on_activate(
                        disabled || !dirty || state.metadata_dirty(cx),
                        cx.listener(|this, _, w, cx| this.local_save(false, w, cx)),
                    ),
            );
        }
        div().child(area.child(
            Button::new("ordinary.sites.source.refresh")
                .label("Reload file and keep my edits")
                .on_activate(
                    disabled
                        || state.other_edits(cx)
                        || state
                            .buffers
                            .can_park(state.text.read(cx).value().as_ref())
                            .is_err(),
                    cx.listener(|this, _, w, cx| this.reload_local_source(false,w,cx)),
                ),
        ))
    }
}
impl<T: SitesScreen> LocalFileControls for T {}
