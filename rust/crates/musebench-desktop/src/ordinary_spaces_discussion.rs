use super::*;
use super::drafts::ReadAction;
use gpui_kit::component::ActiveTheme;

// The host receives trimmed text. Acknowledge the exact untrimmed editor
// value instead, so a late input event cannot erase a newer private draft.
// The fingerprint lives only on the in-flight ticket.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct SubmittedComment([u8; 32]);

impl SubmittedComment {
    fn capture(input: &str) -> Self {
        use sha2::{Digest, Sha256};
        Self(Sha256::digest(input.as_bytes()).into())
    }

    pub(super) fn can_clear(self, current: &str, composing: bool) -> bool {
        !composing && current.encode_utf16().take(4001).count() <= 4000
            && self == Self::capture(current)
    }
}

fn change_marker(ui: &mut SpacesUi, page: &str, serial: u64, action: ReadAction) {
    if ui.busy() || ui.unknown || ui.membership_stale { return; }
    let Some(state) = ui.state.as_ref().filter(|s|
        s["serial"] == serial && s["page"]["id"] == page && s["conflict"] == false)
    else { return; };
    ui.read_pages.change(state, action, ui.show_resolved);
}

// The Spaces protocol stores plain, unthreaded comments. Quotes are part of
// the editable text and remain readable in earlier versions of MuseBench.
fn quote(author: &str, body: &str) -> String {
    let name = author.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut text = body.chars();
    let mut excerpt: String = text.by_ref().take(400).collect();
    if text.next().is_some() { excerpt.push('…'); }
    let mut quoted = format!("> {name} wrote\n");
    for line in excerpt.lines() {
        quoted.push_str("> ");
        quoted.push_str(line);
        quoted.push('\n');
    }
    quoted.push('\n');
    quoted
}

pub(super) fn valid_discussion(value: &Value) -> bool {
    let (Some(offset), Some(total), Some(items)) =
        (value["offset"].as_u64(), value["total"].as_u64(), value["items"].as_array())
    else { return false };
    total <= 200 && offset % 5 == 0 && (offset == 0 || offset < total)
        && items.len() as u64 == total.saturating_sub(offset).min(5)
        && items.iter().all(|c| {
            c["id"].as_str().is_some_and(|s| s.len() == 36)
                && c["text"].as_str().is_some_and(|s| !s.is_empty() && s.len() <= 16000)
                && c["by"].as_str().is_some_and(|s| s.len() <= 400)
                && c["createdAt"].as_str().is_some_and(|s| s.len() <= 64)
                && c["resolved"].is_boolean() && c["canResolve"].is_boolean()
        })
}

// Numbers are one-based positions in the complete append-ordered discussion,
// independent of local filters. The host serves groups of five.
fn jump_request(input: &str, total: u64) -> Option<(u64, u64)> {
    if input.is_empty() || input.len() > 3 || !input.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = input.parse::<u64>().ok()?;
    if total > 200 || number == 0 || number > total { return None; }
    Some((number, (number - 1) / 5 * 5))
}

fn target_comment(discussion: &Value, number: u64) -> Option<(&str, bool)> {
    let total = discussion["total"].as_u64()?;
    let (_, offset) = jump_request(&number.to_string(), total)?;
    if discussion["offset"].as_u64()? != offset { return None; }
    let row = discussion["items"].as_array()?.get((number - 1 - offset) as usize)?;
    Some((row["id"].as_str()?, row["resolved"].as_bool()?))
}

// Copy only a comment still present in the visible, reviewed discussion.
// This includes viewers; copying does not change its read marker or the hub.
fn copy_comment_text<'a>(state: &'a Value, membership: &str, page: &str, serial: u64,
    expected: &Value, show_resolved: bool) -> Option<&'a str> {
    if state["activeId"] != membership || state["page"]["id"] != page
        || state["serial"] != serial || state["conflict"] != false {
        return None;
    }
    let row = state["discussion"]["items"].as_array()?.iter().find(|row| *row == expected)?;
    if row["resolved"] == true && !show_resolved { return None; }
    row["text"].as_str()
}

fn discussion_matches<'a>(discussion: &'a Value, query: &str, show_resolved: bool) -> Vec<&'a str> {
    if query.is_empty() { return Vec::new(); }
    let query = query.to_lowercase();
    discussion["items"].as_array().into_iter().flatten()
        .filter_map(|row| {
            if !show_resolved && row["resolved"] == true { return None; }
            let text = row["text"].as_str()?;
            if !text.to_lowercase().contains(&query) { return None; }
            row["id"].as_str()
        }).collect()
}

// The host supplies one five-comment group at a time. This never implies
// that an unloaded group contains no unresolved comments.
fn next_unresolved(discussion: &Value, query: &str, current: Option<&str>) -> Option<String> {
    let matching = if query.is_empty() { None } else { Some(discussion_matches(discussion, query, true)) };
    let ids: Vec<&str> = discussion["items"].as_array()?.iter().filter(|row| row["resolved"] == false)
        .filter_map(|row| row["id"].as_str())
        .filter(|id| matching.as_ref().is_none_or(|rows| rows.contains(id))).collect();
    if ids.is_empty() { return None; }
    let next = current.and_then(|id| ids.iter().position(|candidate| *candidate == id))
        .map_or(0, |index| (index + 1) % ids.len());
    Some(ids[next].to_owned())
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn unresolved_navigation_is_limited_to_visible_filtered_group() {
    let rows=json!({"items":[{"id":"a","text":"North","resolved":false},
        {"id":"b","text":"North closed","resolved":true}, {"id":"c","text":"South","resolved":false}]});
    assert_eq!(next_unresolved(&rows,"",None).as_deref(),Some("a"));
    assert_eq!(next_unresolved(&rows,"",Some("a")).as_deref(),Some("c"));
    assert_eq!(next_unresolved(&rows,"",Some("c")).as_deref(),Some("a"));
    assert_eq!(next_unresolved(&rows,"north",None).as_deref(),Some("a"));
    assert_eq!(next_unresolved(&rows,"missing",None),None);
}

impl SpacesUi {
    pub(crate) fn private_discussion_visible(&self, cx: &App) -> bool {
        self.show_comments && (!self.discussion_query.is_empty() || !self.discussion_search.read(cx).value().is_empty())
    }

    pub(crate) fn find_loaded_comments(&mut self, w: &mut Window, cx: &mut App) {
        let Some((page,serial)) = self.state.as_ref().and_then(|state|
            Some((state["page"]["id"].as_str()?.to_owned(),state["serial"].as_u64()?))) else { return; };
        if !self.show_comments || !self.can_review_page(&page,serial,w,cx) {return;}
        let query=self.discussion_search.read(cx).value().trim().to_string();
        if query.encode_utf16().count()>200 || query.chars().any(char::is_control) { return; }
        self.discussion_query=query;
        self.discussion_match=None;
        self.jump_target=None;
    }

    fn clear_discussion_search(&mut self, window: &mut Window, cx: &mut App) {
        self.discussion_query.clear();
        self.discussion_match = None;
        self.discussion_search.update(cx, |input,cx| input.set_value("",window,cx));
    }

    pub(super) fn clear_comment_jump(&mut self, window: &mut Window, cx: &mut App) {
        self.jump_target = None;
        self.jump_input.update(cx, |input,cx| input.set_value("", window, cx));
        self.clear_discussion_search(window,cx);
    }

    pub(super) fn reveal_comment(&mut self, number: u64) {
        let target = self.state.as_ref().and_then(|state| target_comment(&state["discussion"], number));
        if let Some((id, resolved)) = target {
            self.jump_target = Some(id.to_owned());
            self.show_resolved |= resolved;
            self.message = format!("Showing comment {number}.");
        } else {
            self.jump_target = None;
            self.message = "The discussion changed. Check the comment number and try again.".into();
        }
    }
}

pub(super) trait SpacesDiscussion: SpacesScreen {
    fn spaces_discussion(&self, mut panel: Stateful<Div>, state: &Value, page_id: &str, serial: u64, blocked: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let editor = self.spaces_ui();
        let has_draft = !editor.comment.read(cx).value().is_empty();
        let unread = editor.read_pages.unread_comments(state, &state["page"]);
        let unread_page = editor.read_pages.unread(state, &state["page"]);
        let page = page_id.to_owned();
        let toggle = if editor.show_comments { "Hide comments" } else { "Show comments" };
        panel = panel.child(Button::new("ordinary.spaces.read-page")
            .label(if unread_page { "Mark page as read" } else { "Mark page as unread" })
            .on_activate(blocked, cx.listener(move |this, _, _, cx| {
                change_marker(this.spaces_ui_mut(), &page, serial, ReadAction::Page(unread_page));
                cx.notify();
            })))
            .child(Button::new("ordinary.spaces.discussion")
                .label(if unread > 0 { format!("{toggle} · {unread} unread") } else { toggle.to_owned() })
                .on_activate(false, cx.listener(|this, _, w, cx| {
                    if this.spaces_ui().composing(w, cx) { return; }
                    this.spaces_ui_mut().show_comments = !this.spaces_ui().show_comments;
                    cx.notify();
                })));
        if has_draft && !editor.show_comments {
            panel = panel.child("Your unsent comment is kept in this window.");
        }
        if !editor.show_comments { return panel; }
        let show_resolved=editor.show_resolved;
        panel=panel.child(Button::new("ordinary.spaces.comments.resolved")
            .label(if show_resolved { "Hide resolved comments" } else { "Show resolved comments" })
            .on_activate(false,cx.listener(move |this,_,_,cx| {
                this.spaces_ui_mut().show_resolved=!show_resolved;
                this.spaces_ui_mut().jump_target = None;
                cx.notify();
            })));
        let discussion = &state["discussion"];
        let offset = discussion["offset"].as_u64().unwrap_or_default();
        let total = discussion["total"].as_u64().unwrap_or_default();
        let matches = discussion_matches(discussion,&editor.discussion_query,show_resolved);
        let unresolved = discussion["items"].as_array().map_or(0, |rows| rows.iter().filter(|row| {
            row["resolved"] == false && (editor.discussion_query.is_empty() || row["id"].as_str()
                .is_some_and(|id| matches.contains(&id)))
        }).count());
        let unresolved_target = next_unresolved(discussion, &editor.discussion_query, editor.jump_target.as_deref());
        let captured_discussion = discussion.clone(); let captured_page = page_id.to_owned();
        let captured_membership = state["activeId"].clone(); let captured_revision = state["page"]["revision"].clone();
        let captured_query = editor.discussion_query.clone(); let captured_selected = editor.jump_target.clone();
        panel = panel.child(div().id("ordinary.spaces.comments.unresolved.count").role(Role::Status)
            .child(format!("{unresolved} unresolved comments in this loaded group{}", if captured_query.is_empty() { "" } else { " matching the filter" })))
            .child(Button::new("ordinary.spaces.comments.unresolved.next").label("Next unresolved comment in this group")
                .on_activate(blocked || unresolved_target.is_none(), cx.listener(move |this, _, w, cx| {
                    let ui = this.spaces_ui();
                    if this.spaces_blocked() || !ui.show_comments || !ui.can_review_page(&captured_page, serial, w, cx)
                        || ui.discussion_query != captured_query || ui.jump_target != captured_selected
                        || !ui.state.as_ref().is_some_and(|s| s["activeId"] == captured_membership
                            && s["page"]["revision"] == captured_revision && s["discussion"] == captured_discussion)
                        || next_unresolved(&captured_discussion, &captured_query, captured_selected.as_deref()) != unresolved_target { return; }
                    this.spaces_ui_mut().jump_target = unresolved_target.clone();
                    cx.notify();
                })));

        let match_index = editor.discussion_match.as_deref()
            .and_then(|id|matches.iter().position(|matched|*matched==id))
            .or_else(||(!matches.is_empty()).then_some(0));
        let selected_match = match_index.and_then(|index|matches.get(index).copied());
        let membership = state["activeId"].as_str().unwrap_or_default().to_owned();
        let search_page = page_id.to_owned();
        let search_membership = membership.clone();
        let clear_page = search_page.clone();
        let clear_membership = membership.clone();
        let clear_query = editor.discussion_query.clone();
        let clear_input = editor.discussion_search.read(cx).value().to_string();
        panel = panel.child(div().id("ordinary.spaces.comments.search.heading").role(Role::Heading)
                .child("Search loaded comments"))
            .child("Filter comment text in the current group only. Resolved comments are included when shown. Other groups are available through discussion navigation. Press Enter to apply.")
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(Input::new(&editor.discussion_search).aria_label("Search text in loaded comments").disabled(blocked))
                .child(Button::new("ordinary.spaces.comments.search.apply").label("Find comments")
                    .on_activate(blocked,cx.listener(move|this,_,w,cx|{
                        let ui=this.spaces_ui();
                        if this.spaces_blocked() || !ui.show_comments || !ui.can_review_page(&search_page,serial,w,cx)
                            || !ui.state.as_ref().is_some_and(|s|s["activeId"]==search_membership && s["discussion"]["offset"]==offset) { return; }
                        this.spaces_ui_mut().find_loaded_comments(w,cx);
                        cx.notify();
                    })))
                .child(Button::new("ordinary.spaces.comments.search.clear").label("Clear comment search")
                    .on_activate(blocked,cx.listener(move|this,_,w,cx|{
                        let ui=this.spaces_ui();
                        if this.spaces_blocked() || !ui.show_comments || !ui.can_review_page(&clear_page,serial,w,cx)
                            || !ui.state.as_ref().is_some_and(|s|s["activeId"]==clear_membership && s["discussion"]["offset"]==offset)
                            || ui.discussion_query != clear_query || ui.discussion_search.read(cx).value() != clear_input
                            || ui.discussion_search.update(cx, |field,cx| field.marked_text_range(w,cx).is_some()) { return; }
                        this.spaces_ui_mut().clear_discussion_search(w,cx);
                        cx.notify();
                    }))));
        if editor.discussion_search.read(cx).value().trim()!=editor.discussion_query {
            panel=panel.child("Choose Find comments to apply the changed search.");
        }
        if !editor.discussion_query.is_empty() {
            let loaded = discussion["items"].as_array().map_or(0,|items|
                items.iter().filter(|row|show_resolved || row["resolved"]!=true).count());
            let summary=match match_index {
                Some(index)=>format!("{} matching comments of {loaded} shown · Result {} of {}",matches.len(),index+1,matches.len()),
                None=>format!("0 matching comments of {loaded} shown"),
            };
            panel=panel.child(format!("Applied search: {}",editor.discussion_query))
                .child(div().id("ordinary.spaces.comments.search.count").role(Role::Status).child(summary));
            let previous=match_index.and_then(|index|index.checked_sub(1));
            let next=match_index.and_then(|index|(index+1<matches.len()).then_some(index+1));
            let mut navigation=div().flex().flex_wrap().gap_2();
            for (key,label,target) in [
                ("ordinary.spaces.comments.search.previous","Previous matching comment",previous),
                ("ordinary.spaces.comments.search.next","Next matching comment",next),
            ] {
                let page=page_id.to_owned();
                let membership=membership.clone();
                let query=editor.discussion_query.clone();
                let selected=selected_match.map(str::to_owned);
                let destination=target.and_then(|index|matches.get(index)).map(|id|(*id).to_owned());
                navigation=navigation.child(Button::new(key).label(label)
                    .on_activate(blocked || destination.is_none(),cx.listener(move|this,_,w,cx|{
                        let Some(destination)=destination.as_ref() else{return;};
                        let ui=this.spaces_ui();
                        if this.spaces_blocked() || !ui.show_comments || !ui.can_review_page(&page,serial,w,cx)
                            || ui.discussion_query!=query || ui.show_resolved!=show_resolved {return;}
                        let Some(state)=ui.state.as_ref().filter(|s|s["activeId"]==membership
                            && s["discussion"]["offset"]==offset) else{return;};
                        let matches=discussion_matches(&state["discussion"],&query,show_resolved);
                        let current=ui.discussion_match.as_deref()
                            .filter(|id|matches.contains(id))
                            .or_else(||matches.first().copied());
                        if current!=selected.as_deref() || !matches.contains(&destination.as_str()) {return;}
                        let ui=this.spaces_ui_mut();
                        ui.discussion_match=Some(destination.clone());
                        ui.jump_target=None;
                        cx.notify();
                    })));
            }
            panel=panel.child(navigation);
            if matches.is_empty() {
                panel=panel.child(div().id("ordinary.spaces.comments.search.empty").role(Role::Status)
                    .child("No comments in this group match. Try another group, show resolved comments, or clear the filter."));
            }
        }
        let can_comment = matches!(state["snapshot"]["self"]["role"].as_str(), Some("owner" | "editor" | "commenter"));
        panel = panel.child(format!("{total} / 200 comments · Display names are self-declared."));
        if total > 0 {
            panel = panel.child("Enter a comment number and press Enter to jump. This does not mark it as read.");
            let jump_page = page_id.to_owned();
            let keyboard_page = page_id.to_owned();
            let keyboard_membership = membership.clone();
            panel = panel.child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().w(px(110.)).capture_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
                    let key = &event.keystroke;
                    if event.is_held || event.prefer_character_input || key.key.as_str() != "enter"
                        || key.modifiers.control || key.modifiers.alt || key.modifiers.shift
                        || crate::ordinary_startup_view::native_composition() { return; }
                    let ui = this.spaces_ui();
                    if this.spaces_blocked() || !ui.show_comments
                        || !ui.jump_input.read(cx).focus_handle(cx).is_focused(w)
                        || !ui.can_review_page(&keyboard_page, serial, w, cx)
                        || !ui.state.as_ref().is_some_and(|s| s["activeId"] == keyboard_membership
                            && s["discussion"]["total"] == total && s["discussion"]["offset"] == offset) { return; }
                    let input = ui.jump_input.read(cx).value();
                    let target = jump_request(&input, total);
                    w.prevent_default(); cx.stop_propagation();
                    let Some((number, destination)) = target else {
                        this.spaces_ui_mut().message = format!("Enter a comment number from 1 to {total}.");
                        cx.notify(); return;
                    };
                    if destination == offset { this.spaces_ui_mut().reveal_comment(number); }
                    else { this.start_spaces(json!({"operation":"pageComments","serial":serial,
                        "pageId":keyboard_page,"offset":destination}), Purpose::JumpComment(number)); }
                    cx.notify();
                })).child(Input::new(&editor.jump_input)
                    .aria_label(format!("Comment number from 1 to {total}")).disabled(blocked)))
                .child(Button::new("ordinary.spaces.comments.jump").label("Go to comment")
                    .on_activate(blocked, cx.listener(move |this, _, w, cx| {
                        let ui = this.spaces_ui();
                        if this.spaces_blocked() || !ui.show_comments
                            || !ui.can_review_page(&jump_page, serial, w, cx)
                            || !ui.state.as_ref().is_some_and(|s| s["discussion"]["total"] == total
                                && s["discussion"]["offset"] == offset) { return; }
                        let input = ui.jump_input.read(cx).value();
                        let Some((number, destination)) = jump_request(&input, total) else {
                            this.spaces_ui_mut().message = format!("Enter a comment number from 1 to {total}.");
                            cx.notify();
                            return;
                        };
                        if destination == offset {
                            this.spaces_ui_mut().reveal_comment(number);
                        } else {
                            this.start_spaces(json!({"operation":"pageComments","serial":serial,
                                "pageId":jump_page,"offset":destination}), Purpose::JumpComment(number));
                        }
                        cx.notify();
                    }))));
            let page = page_id.to_owned();
            let has_unread = discussion["items"].as_array().is_some_and(|items| {
                items.iter().enumerate().any(|(index, item)| (show_resolved || item["resolved"] != true)
                    && !editor.read_pages.comment_read(state, offset as usize + index))
            });
            panel = panel.child("Read markers stay in this window. Unread counts include resolved comments.")
                .child(Button::new("ordinary.spaces.comments.mark-visible").label("Mark displayed comments as read")
                    .on_activate(blocked || !has_unread || !editor.discussion_query.is_empty(), cx.listener(move |this, _, _, cx| {
                        if this.spaces_ui().show_resolved != show_resolved || !this.spaces_ui().discussion_query.is_empty() { return; }
                        change_marker(this.spaces_ui_mut(), &page, serial, ReadAction::Visible);
                        cx.notify();
                    })));
            if let Some(destination) = editor.read_pages.next_unread(state) {
                let page = page_id.to_owned();
                panel = panel.child(Button::new("ordinary.spaces.comments.next-unread").label("Next group with unread comments")
                    .on_activate(blocked, cx.listener(move |this, _, w, cx| {
                        let ui = this.spaces_ui();
                        if !ui.can_review_page(&page, serial, w, cx) || !ui.state.as_ref().is_some_and(
                            |s| ui.read_pages.next_unread(s) == Some(destination)) { return; }
                        this.spaces_ui_mut().show_resolved = true;
                        this.start_spaces(json!({"operation":"pageComments","serial":serial,
                            "pageId":page,"offset":destination}), Purpose::Comments);
                        cx.notify();
                    })));
            }
        }
        if total == 0 {
            panel = panel.child("No comments yet.");
        } else if total > 5 {
            panel = panel.child(format!("Comments {}–{} of {total}", offset + 1, (offset + 5).min(total)));
        }
        if !show_resolved && discussion["items"].as_array().is_some_and(|rows| !rows.is_empty() && rows.iter().all(|row|row["resolved"]==true)) {
            panel=panel.child("All comments in this group are resolved.");
        }
        // Pin the requested row above long replies without changing its
        // absolute position for read markers, quotes or moderation actions.
        let mut entries: Vec<_> = discussion["items"].as_array().into_iter().flatten().enumerate().collect();
        if let Some(target) = editor.jump_target.as_deref().or(selected_match) {
            entries.sort_by_key(|(_, entry)| entry["id"] != target);
        }
        for (row, entry) in entries {
            let comment_id = entry["id"].as_str().unwrap_or_default().to_owned();
            let resolved = entry["resolved"] == true;
            if resolved && !show_resolved { continue; }
            if !editor.discussion_query.is_empty() && !matches.contains(&comment_id.as_str()) { continue; }
            let status = if resolved { "Resolved" } else { "Open" };
            let author = entry["by"].as_str().unwrap_or_default();
            let body = entry["text"].as_str().unwrap_or_default();
            let at = local_time(&entry["createdAt"]);
            let position = offset as usize + row;
            let read = editor.read_pages.comment_read(state, position);
            let marker = if read { "Read" } else { "Unread" };
            let search_selected = selected_match == Some(comment_id.as_str());
            let selected = editor.jump_target.as_deref() == Some(comment_id.as_str()) || search_selected;
            let prefix = if search_selected { "Selected search match · Comment" } else if selected { "Selected comment" } else { "Comment" };
            let label = format!("{prefix} {} · {author} · {at} · {status} · {marker}\n{body}", position + 1);
            let mut comment_row = div().id(SharedString::from(format!("ordinary.spaces.comment.{comment_id}")))
                .role(Role::Group).aria_label(label.clone()).child(label);
            if selected { comment_row = comment_row.border_1().border_color(cx.theme().border).p_2(); }
            panel = panel.child(comment_row);
            // Native comment rows are static text. Provide the same practical
            // access to copying that selectable comment text has in Electron.
            let membership = state["activeId"].as_str().unwrap_or_default().to_owned();
            let copy_page = page_id.to_owned();
            let expected = entry.clone();
            panel = panel.child(Button::new(SharedString::from(format!("ordinary.spaces.comment.copy.{comment_id}")))
                .label(format!("Copy comment {} text", position + 1))
                .on_activate(blocked, cx.listener(move |this, _, window, cx| {
                    let ui = this.spaces_ui();
                    if this.spaces_blocked() || !ui.show_comments
                        || !ui.can_review_page(&copy_page, serial, window, cx) { return; }
                    let text = ui.state.as_ref().and_then(|state| copy_comment_text(
                        state, &membership, &copy_page, serial, &expected, ui.show_resolved,
                    ));
                    if let Some(text) = text {
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.to_owned()));
                        this.spaces_ui_mut().message = "Comment text copied.".into();
                        cx.notify();
                    }
                })));
            let page = page_id.to_owned();
            let action = if read { "unread" } else { "read" };
            panel = panel.child(Button::new(SharedString::from(format!("ordinary.spaces.mark.{comment_id}")))
                .label(format!("Mark comment {} as {action}", position + 1))
                .on_activate(blocked, cx.listener(move |this, _, _, cx| {
                    change_marker(this.spaces_ui_mut(), &page, serial, ReadAction::One(position, !read));
                    cx.notify();
                })));
            if can_comment && total < 200 {
                let quoted = quote(author, body);
                let page = page_id.to_owned();
                let index = offset + row as u64 + 1;
                panel = panel.child(Button::new(SharedString::from(format!("ordinary.spaces.reply.{comment_id}")))
                    .label(format!("Quote comment {index} in a reply"))
                    .on_activate(blocked, cx.listener(move |this, _, window, cx| {
                        let ui = this.spaces_ui();
                        if ui.busy() || ui.composing(window, cx)
                            || !ui.state.as_ref().is_some_and(|s| s["serial"]==serial && s["page"]["id"]==page)
                        { return; }
                        let draft = ui.comment.read(cx).value();
                        let next = format!("{quoted}{draft}");
                        if next.encode_utf16().count() > 4000 {
                            this.spaces_ui_mut().message = "The quote would exceed the 4,000 character limit.".into();
                        } else {
                            ui.comment.update(cx, |input, cx| {
                                input.set_value(next, window, cx);
                                input.focus(window, cx);
                            });
                            this.spaces_ui_mut().message = "Quote added to your draft. Your reply will appear as a new comment.".into();
                        }
                        cx.notify();
                    })));
            }
            if can_comment && entry["canResolve"] == true {
                let page = page_id.to_owned();
                let index = offset + row as u64 + 1;
                let action = if resolved { "Reopen" } else { "Resolve" };
                panel = panel.child(Button::new(SharedString::from(format!("ordinary.spaces.resolve.{comment_id}")))
                    .label(format!("{action} comment {index}")).on_activate(blocked, cx.listener(move |this, _, w, cx| {
                        if !this.spaces_ui().can_review_page(&page, serial, w, cx) { return; }
                        this.start_spaces(json!({"operation":"resolveComment","serial":serial,"pageId":page,"commentId":comment_id,"resolved":!resolved}), Purpose::ResolveComment);
                        cx.notify();
                    })));
            }
        }
        let last = total.saturating_sub(1) / 5 * 5;
        for (key, label, destination) in [
            ("ordinary.spaces.comments.first","First comments",(offset > 5).then_some(0)),
            ("ordinary.spaces.comments.previous","Previous comments",offset.checked_sub(5)),
            ("ordinary.spaces.comments.next","Next comments",(offset + 5 < total).then_some(offset + 5)),
            ("ordinary.spaces.comments.latest","Latest comments",(last > offset + 5).then_some(last)),
        ] {
            if let Some(destination) = destination {
                let page = page_id.to_owned();
                panel = panel.child(Button::new(key).label(label).on_activate(blocked, cx.listener(move |this, _, w, cx| {
                        if !this.spaces_ui().can_review_page(&page, serial, w, cx) { return; }
                        this.start_spaces(json!({"operation":"pageComments","serial":serial,"pageId":page,"offset":destination}), Purpose::Comments);
                        cx.notify();
                    })));
            }
        }
        if !can_comment {return panel.child("Viewer access lets you read comments and revision history.");}
        let input = editor.comment.read(cx).value();
        let length = input.encode_utf16().count();
        let cannot_post = blocked || total >= 200 || input.trim_matches(musebench_core::work::document::js_whitespace).is_empty() || length > 4000;
        let page = page_id.to_owned();
        if total >= 200 {
            panel = panel.child("This page has reached its 200-comment limit.");
        }
        let name = state["snapshot"]["self"]["name"].as_str().unwrap_or_default();
        panel.child(format!("Comment as {name} · {length} / 4,000 characters"))
            .child(Textarea::new(&editor.comment).aria_label("New page comment").disabled(blocked || total >= 200 && !has_draft))
            .child(Button::new("ordinary.spaces.comment.post").label("Post comment").on_activate(cannot_post, cx.listener(move |this, _, window, cx| {
                    if !this.spaces_ui().can_review_page(&page, serial, window, cx) { return; }
                    let input = this.spaces_ui().comment.read(cx).value();
                    let text = input.trim_matches(musebench_core::work::document::js_whitespace);
                    if text.is_empty() || input.encode_utf16().count() > 4000 {return;}
                    let submitted = SubmittedComment::capture(&input);
                    this.start_spaces(json!({"operation":"comment","serial":serial,"pageId":page,"text":text}), Purpose::PostComment(submitted));
                    cx.notify();
                })))
    }
}

impl<T:SpacesScreen> SpacesDiscussion for T {}

#[cfg(test)]
mod comment_ack_tests {
    use super::SubmittedComment;

    #[core::prelude::v1::test]
    fn spaces_comment_ack_only_clears_the_submitted_untrimmed_draft() {
        let typed = "  Review this 🌙\n";
        let sent = SubmittedComment::capture(typed);
        assert!(sent.can_clear(typed, false));
        assert!(!sent.can_clear(typed, true));
        assert!(!sent.can_clear(typed.trim(), false));
        assert!(!sent.can_clear("A second comment", false));
        assert!(!sent.can_clear("", false));
    }

    #[core::prelude::v1::test]
    fn spaces_comment_ack_respects_the_utf16_boundary() {
        let exact = "🌙".repeat(2000);
        let sent = SubmittedComment::capture(&exact);
        assert!(sent.can_clear(&exact, false));
        assert!(!sent.can_clear(&format!("{exact}x"), false));
    }
}

#[cfg(test)]
mod comment_jump_tests {
    use super::{copy_comment_text, jump_request, target_comment};
    use serde_json::json;

    #[core::prelude::v1::test]
    fn spaces_comment_jump_checks_bounds_and_whole_group_offsets() {
        for n in 1..=200 {
            let (number, offset) = jump_request(&n.to_string(), 200).unwrap();
            assert_eq!(number, n);
            assert_eq!(offset % 5, 0);
            assert!(offset < number && number <= offset + 5);
        }
        for invalid in ["", "0", "+1", "3.5", " 2", "0060", "201", "２"] {
            assert!(jump_request(invalid, 200).is_none());
        }
        assert_eq!(jump_request("5", 10), Some((5, 0)));
        assert_eq!(jump_request("6", 10), Some((6, 5)));
        assert!(jump_request("3", 2).is_none());
        assert!(jump_request("1", 201).is_none());
    }

    #[core::prelude::v1::test]
    fn spaces_comment_jump_finds_resolved_rows_without_renumbering() {
        let group = json!({"offset":5, "total":7, "items":[
            {"id":"hidden", "resolved":true}, {"id":"visible", "resolved":false}
        ]});
        assert_eq!(target_comment(&group, 6), Some(("hidden", true)));
        assert_eq!(target_comment(&group, 7), Some(("visible", false)));
        assert_eq!(target_comment(&group, 5), None);
        assert_eq!(target_comment(&group, 8), None);
    }

    #[core::prelude::v1::test]
    fn spaces_comment_copy_requires_current_visible_exact_row() {
        let row = json!({"id":"7","text":"Keep 🌙\nnew line","by":"A","resolved":false});
        let mut state = json!({"activeId":"membership","serial":3,"conflict":false,
            "page":{"id":"page"},"discussion":{"items":[row]}});
        assert_eq!(copy_comment_text(&state,"membership","page",3,&row,false), Some("Keep 🌙\nnew line"));
        assert!(copy_comment_text(&state,"other","page",3,&row,false).is_none());
        assert!(copy_comment_text(&state,"membership","other",3,&row,false).is_none());
        assert!(copy_comment_text(&state,"membership","page",2,&row,false).is_none());
        state["discussion"]["items"][0]["resolved"] = true.into();
        let resolved = &state["discussion"]["items"][0];
        assert!(copy_comment_text(&state,"membership","page",3,&row,true).is_none());
        assert!(copy_comment_text(&state,"membership","page",3,resolved,false).is_none());
        assert!(copy_comment_text(&state,"membership","page",3,resolved,true).is_some());
    }
}

#[cfg(test)]
mod comment_filter_tests {
    use super::discussion_matches;
    use serde_json::json;
    #[core::prelude::v1::test]
    fn matches_only_loaded_visible_comment_text_case_insensitively() {
        let rows = json!({"items":[{"id":"a","text":"Hello World","resolved":false},
            {"id":"b","text":"HELLO again","resolved":true}, {"id":"c","text":"other","resolved":false}]});
        assert_eq!(discussion_matches(&rows,"hello",false), vec!["a"]);
        assert_eq!(discussion_matches(&rows,"hello",true), vec!["a","b"]);
        assert!(discussion_matches(&rows,"missing",true).is_empty());
        assert!(discussion_matches(&rows,"",true).is_empty());
    }
}
