use super::*;
use musebench_core::history_find::js_lowercase;
use musebench_core::work::document::js_whitespace;
use sha2::{Digest, Sha256};

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum PageFilter {
    #[default]
    All,
    Notes,
    Work,
    Drafts,
    Updated,
    Unread,
}

fn filter_current(old_filter: PageFilter, old_query: &str, current_filter: PageFilter, current_query: &str) -> bool {
    old_filter == current_filter && old_query == current_query
}

fn parked_copy_allowed(blocked: bool, visible: bool, active: bool, composing: bool, same: bool) -> bool {
    !blocked && visible && active && !composing && same
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn parked_copy_requires_current_foreground_view() {
    assert!(parked_copy_allowed(false, true, true, false, true));
    assert!(!parked_copy_allowed(true, true, true, false, true));
    assert!(!parked_copy_allowed(false, false, true, false, true));
    assert!(!parked_copy_allowed(false, true, false, false, true));
    assert!(!parked_copy_allowed(false, true, true, true, true));
    assert!(!parked_copy_allowed(false, true, true, false, false));
}

fn parked_copy_basis(state: &Value, page: &str, text: &str) -> Option<(Value, [u8; 32])> {
    let identity = ParkedNavigation::identity(state)?;
    let row = state["snapshot"]["pages"].as_array()?.iter().find(|row| row["id"] == page)?;
    let revision = row["revision"].as_u64()?;
    let mut digest = Sha256::new();
    digest.update((page.len() as u64).to_le_bytes());
    digest.update(page.as_bytes());
    digest.update(revision.to_le_bytes());
    digest.update((text.len() as u64).to_le_bytes());
    digest.update(text.as_bytes());
    Some((identity, digest.finalize().into()))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn parked_copy_basis_rejects_other_room_grant_page_revision_and_text() {
    let state = json!({"activeId":"m", "serial":3, "spaces":[{"id":"m","guest":true}],
        "snapshot":{"space":{"id":"r","createdAt":"created"},
            "self":{"id":"u","joinedAt":"joined","role":"editor"},
            "pages":[{"id":"p","revision":2}]},"page":{"id":"other","revision":1}});
    let original = parked_copy_basis(&state, "p", "private").unwrap();
    assert!(parked_copy_basis(&state, "p", "private").as_ref() == Some(&original));
    for pointer in ["/activeId", "/snapshot/space/id", "/snapshot/self/joinedAt", "/page/id"] {
        let mut changed = state.clone(); *changed.pointer_mut(pointer).unwrap() = json!("changed");
        assert!(parked_copy_basis(&changed, "p", "private").as_ref() != Some(&original));
    }
    let mut changed = state.clone(); changed["snapshot"]["pages"][0]["revision"] = json!(3);
    assert!(parked_copy_basis(&changed, "p", "private").as_ref() != Some(&original));
    assert!(parked_copy_basis(&state, "p", "new private").as_ref() != Some(&original));
}

fn draft_name(title: &str) -> &str {
    let trimmed = title.trim_matches(js_whitespace);
    if trimmed.is_empty() { "Untitled draft" } else { trimmed }
}

pub(super) trait SpacesPages: SpacesScreen {
    fn space_page_list(
        &self,
        mut panel: Stateful<Div>,
        state: &Value,
        serial: u64,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let ui = self.spaces_ui();
        let input = &ui.page_search;
        let query = input.read(cx).value();
        let folded = js_lowercase(query.trim_matches(js_whitespace));
        let rendered_query = query.to_string();
        let rendered_filter = ui.page_filter;
        let entries = state["snapshot"]["pages"].as_array().map(Vec::as_slice).unwrap_or_default();
        let mut drafts = 0;
        let mut updated = 0;
        let mut unread = 0;
        let mut rows = Vec::new();
        for page in entries {
            let Some(id) = page["id"].as_str() else { continue; };
            let artifact = page["type"] == "artifact";
            if artifact && self.full_spaces() || !artifact && page["type"] != "note" {continue;}
            let note = ui.draft_summary(state, Some(id), cx);
            let unsent = ui.has_comment_draft(state, id, cx);
            let newer = ui.read_pages.newer(state, page);
            let unseen = ui.read_pages.unread(state, page);
            let comments = ui.read_pages.unread_comments(state, page);
            if note.is_some() || unsent {drafts += 1;}
            if newer {updated += 1;}
            if unseen || comments > 0 {unread += 1;}
            rows.push((page, id, artifact, note, unsent, newer, unseen, comments));
        }
        let new_note = ui.draft_summary(state, None, cx);
        if new_note.is_some() { drafts += 1; }
        panel = panel.child(div().id("ordinary.spaces.pages.count").role(Role::Heading)
            .child(format!("Pages · {} / 100", entries.len())));
        if drafts > 0 {
            panel = panel.child("Local drafts stay private in this window. Save or copy them before closing it.");
        }
        let membership = state["activeId"].clone();
        let filters_blocked = ui.membership_stale || ui.unknown || busy;
        let mut filters = div().flex().flex_wrap().gap_2();
        for (key, filter, label) in [
            ("all", PageFilter::All, "All pages".to_owned()),
            ("notes", PageFilter::Notes, "Markdown".to_owned()),
            ("work", PageFilter::Work, "Published Work".to_owned()),
            ("drafts", PageFilter::Drafts, format!("Local drafts ({drafts})")),
            ("updated", PageFilter::Updated, format!("Updated since opening ({updated})")),
            ("unread", PageFilter::Unread, format!("Unread ({unread})")),
        ] {
            if filter == PageFilter::Work && self.full_spaces() { continue; }
            let membership = membership.clone();
            let expected_query = rendered_query.clone();
            filters = filters.child(Button::new(SharedString::from(format!("ordinary.spaces.pages.filter.{key}")))
                .label(label)
                .on_activate(filters_blocked || ui.page_filter == filter, cx.listener(move |this,_,_,cx| {
                    let ui = this.spaces_ui();
                    if this.spaces_blocked() || ui.busy() || ui.membership_stale || ui.unknown
                        || !ui.state.as_ref().is_some_and(|s|s["activeId"]==membership && s["serial"]==serial)
                        || !filter_current(rendered_filter, &expected_query, ui.page_filter, &ui.page_search.read(cx).value()) {return;}
                    this.spaces_ui_mut().page_filter = filter;
                    cx.notify();
                })));
        }
        panel = panel.child(filters).child(Input::new(input).aria_label("Search space pages").disabled(filters_blocked));
        if ui.page_filter == PageFilter::Unread {
            panel = panel.child("Unread pages and comments in this window. Comment counts reflect the last time you opened each page.");
        }
        if !query.is_empty() || ui.page_filter != PageFilter::All {
            let expected_query = rendered_query.clone();
            let expected_membership = membership.clone();
            panel = panel.child(
                Button::new("ordinary.spaces.pages.clear")
                    .label("Clear page search and filters")
                    .on_activate(
                        filters_blocked,
                        cx.listener(move |this, _, w, cx| {
                            let ui = this.spaces_ui();
                            if this.spaces_blocked() || ui.busy() || ui.membership_stale || ui.unknown
                                || !ui.state.as_ref().is_some_and(|s|s["activeId"]==expected_membership && s["serial"]==serial)
                                || !filter_current(rendered_filter, &expected_query, ui.page_filter, &ui.page_search.read(cx).value())
                                || ui.page_search.update(cx, |field,cx|field.marked_text_range(w,cx).is_some()) {return;}
                            let ui=this.spaces_ui_mut();
                            ui.page_filter=PageFilter::All;
                            ui.page_search.update(cx, |field, cx| {
                                field.set_value("", w, cx);
                                field.focus(w, cx);
                            });
                            cx.notify();
                        }),
                    ),
            );
        }
        let blocked = busy || ui.space_form_dirty(cx) || ui.membership_stale;
        let rendered_page = state["page"]["id"].clone();
        let mut matched = false;
        if let Some((title, _)) = new_note.filter(|(title, _)| {
            matches!(ui.page_filter, PageFilter::All | PageFilter::Notes | PageFilter::Drafts)
                && js_lowercase(draft_name(title)).contains(&folded)
        }) {
            let open = state["page"].is_null();
            let action = if open { "Editing new draft" } else { "Resume new draft" };
            let expected_membership = membership.clone();
            let expected_page = rendered_page.clone();
            panel = panel.child(Button::new("ordinary.spaces.pages.new-draft")
                .label(format!("{action} · {}", draft_name(&title)))
                .on_activate(blocked || open || state["conflict"] == true, cx.listener(move |this,_,w,cx| {
                    let ui = this.spaces_ui();
                    if this.spaces_blocked() || ui.busy() || ui.membership_stale || ui.unknown || !ui.state.as_ref().is_some_and(|s| s["activeId"] == expected_membership && s["serial"] == serial && s["page"]["id"] == expected_page) { return; }
                    this.spaces_ui_mut().begin_new_note(w,cx);
                    cx.notify();
                })));
            matched = true;
        }
        for (page, id, artifact, note, unsent, newer, unseen, comments) in rows {
            let visible = match ui.page_filter {
                PageFilter::All => true,
                PageFilter::Notes => !artifact,
                PageFilter::Work => artifact,
                PageFilter::Drafts => note.is_some() || unsent,
                PageFilter::Updated => newer,
                PageFilter::Unread => unseen || comments > 0,
            };
            if !visible { continue; }
            let title = page["title"].as_str().unwrap_or("Untitled");
            let author = page["updatedBy"].as_str().unwrap_or("");
            let local = note.as_ref().map(|d| draft_name(&d.0)).unwrap_or_default();
            if !folded.is_empty() && !js_lowercase(&format!("{title} {author} {local}")).contains(&folded) {
                continue;
            }
            let id = id.to_owned();
            let mut metadata = format!("{} · v{} · {author} · {}",
                if artifact { "Published Work" } else { "Markdown" }, page["revision"], local_time(&page["updatedAt"]));
            if newer { metadata.push_str(" · Updated since opening"); }
            if unseen { metadata.push_str(" · Unread page"); }
            if comments > 0 { metadata.push_str(&format!(" · Unread comments ({comments})")); }
            if let Some((_, revision)) = &note {
                metadata.push_str(&format!(" · Local draft “{local}”"));
                if artifact || *revision != page["revision"].as_u64() {
                    metadata.push_str(" · Saved page changed");
                }
            }
            if unsent { metadata.push_str(" · Unsent comment"); }
            let caption = div().id(SharedString::from(format!("ordinary.spaces.page.meta.{id}")))
                .role(Role::Paragraph).text_sm().child(metadata);
            let copy = if (note.is_some() || unsent) && state["page"]["id"] != id {
                let draft_page = id.clone();
                let basis = ui.parked_text(&draft_page, serial)
                    .and_then(|text| parked_copy_basis(state, &draft_page, &text));
                Some(Button::new(SharedString::from(format!("ordinary.spaces.page.copy-drafts.{id}")))
                    .label(format!("Copy unsaved text for {title}"))
                    .on_activate(busy || ui.membership_stale || basis.is_none(), cx.listener(move |this,_,window,cx| {
                        let ui = this.spaces_ui();
                        let Some(text) = ui.parked_text(&draft_page, serial) else { return; };
                        let current = ui.state.as_ref().and_then(|state| parked_copy_basis(state, &draft_page, &text));
                        if !parked_copy_allowed(this.spaces_blocked(), window.is_visible(), window.is_window_active(),
                            ui.composing(window,cx), basis.is_some() && current == basis) { return; }
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                        this.spaces_ui_mut().message = "Unsaved text copied to the system clipboard.".into();
                        cx.notify();
                    })))
            } else { None };
            let expected_membership = membership.clone();
            let expected_page = rendered_page.clone();
            let target_revision = page["revision"].clone();
            let button = if artifact {
                let revision = page["revision"].clone();
                let key = SharedString::from(format!("ordinary.spaces.artifact.{id}"));
                Button::new(key).label(format!("Read artifact · {title}")).on_activate(blocked,cx.listener(move|this,_,w,cx|{
                    let ui = this.spaces_ui();
                    if this.spaces_blocked() || ui.busy() || ui.membership_stale || ui.unknown
                        || !ui.state.as_ref().is_some_and(|s| s["activeId"] == expected_membership && s["serial"] == serial
                            && s["page"]["id"] == expected_page && s["snapshot"]["pages"].as_array().is_some_and(|rows|
                                rows.iter().any(|row| row["id"] == id && row["revision"] == target_revision))) { return; }
                    if !this.spaces_ui_mut().retain_page_before_navigation(w, cx) {
                        cx.notify();
                        return;
                    }
                    this.start_spaces(json!({"operation":"readArtifact","serial":serial,"pageId":id,"expectedRevision":revision}),Purpose::Artifact);
                    cx.notify();
                }))
            } else {
                let key = SharedString::from(format!("ordinary.spaces.page.{id}"));
                Button::new(key).label(title.to_owned()).on_activate(
                    blocked,
                    cx.listener(move |this, _, w, cx| {
                    let ui = this.spaces_ui();
                    if this.spaces_blocked() || ui.busy() || ui.membership_stale || ui.unknown
                        || !ui.state.as_ref().is_some_and(|s| s["activeId"] == expected_membership && s["serial"] == serial
                            && s["page"]["id"] == expected_page && s["snapshot"]["pages"].as_array().is_some_and(|rows|
                                rows.iter().any(|row| row["id"] == id && row["revision"] == target_revision))) { return; }
                        if !this.spaces_ui_mut().retain_page_before_navigation(w, cx) {
                            cx.notify();
                            return;
                        }
                        this.start_spaces(
                            json!({"operation":"openPage","serial":serial,"pageId":id}),
                            Purpose::Open,
                        );
                        cx.notify();
                    }),
                )
            };
            matched = true;
            panel = panel.child(div().flex().flex_col().gap_1().min_w_0().child(button).child(caption));
            if let Some(copy) = copy {panel = panel.child(copy);}
        }
        if !matched {
            let message = if !folded.is_empty() { "No pages match your search" } else {
                match ui.page_filter {
                    PageFilter::Unread => "No unread pages or comments in the last check.",
                    PageFilter::Updated => "No pages you opened in this window have a newer revision.",
                    PageFilter::Drafts => "No unsaved notes or comments in this space.",
                    PageFilter::Notes => "There are no Markdown pages in this space.",
                    PageFilter::Work => "There is no published Work in this space.",
                    PageFilter::All if matches!(state["snapshot"]["self"]["role"].as_str(),Some("owner"|"editor")) =>
                        "Write a note or publish a saved Work artifact to start this space.",
                    PageFilter::All => "Pages published by an owner or editor will appear here.",
                }
            };
            panel = panel.child(
                div()
                    .id("ordinary.spaces.pages.empty")
                    .role(Role::Status)
                    .aria_label(message)
                    .child(message),
            );
        }
        panel
    }
}
impl<T: SpacesScreen> SpacesPages for T {}

#[cfg(test)]
mod filter_guard_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn stale_filter_actions_do_not_override_new_search_or_filter() {
        assert!(filter_current(PageFilter::All, "note", PageFilter::All, "note"));
        assert!(!filter_current(PageFilter::All, "note", PageFilter::Notes, "note"));
        assert!(!filter_current(PageFilter::All, "note", PageFilter::All, "new"));
    }
}
