//! Metadata-only profile recovery inventory and exact reviewed cleanup/copy.
use super::*;
use gpui_kit::component::{input::{Input, InputEvent, InputState}, ActiveTheme, button::ButtonVariants as _};
use gpui_kit::assets::IconName;
use musebench_platform::ordinary_profile::SpacesDraftInventory;

pub(in crate::ordinary_startup_view::spaces) struct Review {
    rows: Vec<SpacesDraftInventory>,
    selected: Option<SpacesDraftInventory>,
    page: usize,
    filter: Option<Entity<InputState>>,
    query: String,
    _filter_change: Option<Subscription>,
    store: SpacesDraftRecovery,
}

enum InventoryAction {
    Copy(SpacesDraftKey),
    Discard,
}

fn inventory_operation_current(state: &Option<State>, expected: &Arc<()>) -> bool {
    matches!(state.as_ref(), Some(State::Working(current)) if Arc::ptr_eq(current, expected))
}

fn earlier_current(ui: &SpacesUi, row: &SpacesDraftInventory, cx: &App) -> Option<SpacesDraftKey> {
    let current = ui.draft_recovery_key(cx)?;
    let old_revision = row.key.revision?;
    let current_revision = current.revision?;
    let mut prior = current.clone();
    prior.revision = Some(old_revision);
    (old_revision > 0 && old_revision < current_revision && prior == row.key).then_some(current)
}

fn same_grant(a: &SpacesDraftKey, b: &SpacesDraftKey) -> bool {
    a.membership == b.membership && a.room == b.room && a.member == b.member
        && a.created_at == b.created_at && a.joined_at == b.joined_at && a.role == b.role
}

// These values identify an exact recovery scope only. Never include a note
// title, body, comment, preview or other saved collaboration content here.
fn describe(row: &SpacesDraftInventory) -> String {
    let page = match (&row.key.page, row.key.revision) {
        (Some(page), Some(revision)) => format!("Page {page} · saved revision {revision}"),
        (None, None) => "New note · no saved page revision".into(),
        _ => "Invalid page scope".into(),
    };
    format!(
        "{page}\nRoom {} · membership {}\nMember {} · role {}\nRoom created {} · grant joined {}\n{} notes · {} comments",
        row.key.room, row.key.membership, row.key.member, row.key.role,
        row.key.created_at, row.key.joined_at, row.notes, row.comments,
    )
}

impl OrdinaryStartupView {
    pub(super) fn review_draft_inventory(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.recovery.is_some() || spaces.ui.busy() || spaces.ui.composing(w, cx) { return; }
        let profile = spaces.actor.profile.clone();
        let mount = spaces.ui.page_search.entity_id();
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let job = cx.background_executor().spawn(async move {
            let mut store = SpacesDraftRecovery::review(profile.clone())?;
            let rows = store.inventory(&profile)?;
            Ok::<_, &'static str>((rows, store))
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                let eligible = view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !inventory_operation_current(&spaces.recovery, &operation) { return; }
                spaces.recovery = None;
                if eligible {
                    match result {
                        Ok((rows, store)) => {
                            let mut review = Review { rows, selected: None, page: 0, filter: None,
                                query: String::new(), _filter_change: None, store };
                            let field = cx.new(|cx| InputState::new(w, cx).placeholder("Filter room name or scope"));
                            review._filter_change = Some(cx.subscribe_in(&field, w, |view, field, event, w, cx| {
                                if matches!(event, InputEvent::PressEnter { secondary: false, shift: false }) {
                                    view.filter_inventory(field, false, w, cx);
                                }
                            }));
                            review.filter = Some(field);
                            spaces.recovery = Some(State::Inventory(review));
                        },
                        Err(message) => view.status = message.into(),
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn select_inventory_cleanup(&mut self, row: SpacesDraftInventory, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        if let Some(State::Inventory(review)) = self.spaces.as_mut().and_then(|s| s.recovery.as_mut()) {
            if review.rows.contains(&row) {
                review.selected = Some(row);
                cx.notify();
            }
        }
    }

    fn apply_inventory(&mut self, selected: SpacesDraftInventory, copy: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(spaces) = self.spaces.as_mut() else { return; };
        if spaces.ui.busy() || spaces.ui.composing(w, cx) { return; }
        let Some(State::Inventory(review)) = spaces.recovery.as_ref() else { return; };
        if !review.rows.contains(&selected) { return; }
        let action = if copy {
            let Some(current) = earlier_current(&spaces.ui, &selected, cx) else { return; };
            InventoryAction::Copy(current)
        } else {
            if review.selected.as_ref() != Some(&selected) { return; }
            InventoryAction::Discard
        };
        let current = match &action {
            InventoryAction::Copy(key) => Some(key.clone()),
            InventoryAction::Discard => None,
        };
        let Some(State::Inventory(mut review)) = spaces.recovery.take() else { return; };
        let operation = Arc::new(());
        spaces.recovery = Some(State::Working(operation.clone()));
        let profile = spaces.actor.profile.clone();
        let mount = spaces.ui.page_search.entity_id();
        let job = cx.background_executor().spawn(async move {
            match action {
                InventoryAction::Copy(current) => review.store.copy_earlier(&profile, &selected, &current).map(Some),
                InventoryAction::Discard => review.store.discard_inventory_scope(&profile, &selected).map(|_| None),
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |view, w, cx| {
                let eligible = view.recovery_panel_ready() && w.is_visible() && w.is_window_active();
                let Some(spaces) = view.spaces.as_mut().filter(|s| s.ui.page_search.entity_id() == mount) else { return; };
                if !inventory_operation_current(&spaces.recovery, &operation) { return; }
                spaces.recovery = None;
                view.status = match result {
                    Ok(None) => "The reviewed protected draft scope was removed. Other drafts were retained.".into(),
                    Ok(Some(records)) if eligible && current.is_some() && spaces.ui.draft_recovery_key(cx) == current => {
                        let text = records.iter().map(|record| match &record.content {
                            SpacesDraftContent::Note { title, body } => format!("{title}\n\n{body}"),
                            SpacesDraftContent::Comment { text } => text.clone(),
                        }).collect::<Vec<_>>().join("\n\n");
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text));
                        "Earlier private draft copied to the clipboard. The current editor and protected copy were retained.".into()
                    }
                    Ok(Some(_)) => "The current Spaces owner or page changed. No historical text was copied.".into(),
                    Err(message) => message.into(),
                };
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn filter_inventory(&mut self, field: &Entity<InputState>, clear: bool, w: &mut Window, cx: &mut Context<Self>) {
        if !self.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
        let Some(State::Inventory(review)) = self.spaces.as_mut().and_then(|s| s.recovery.as_mut()) else { return; };
        if review.selected.is_some() || review.filter.as_ref() != Some(field)
            || field.update(cx, |input, cx| input.marked_text_range(w, cx).is_some()) { return; }
        let query = if clear { field.update(cx, |input, cx| input.set_value("", w, cx)); String::new() }
            else { field.read(cx).value().trim().to_string() };
        if query.encode_utf16().count() > 100 || query.chars().any(char::is_control) { return; }
        review.query = query.to_lowercase();
        review.page = 0;
        cx.notify();
    }

    pub(super) fn spaces_inventory_controls(&self, mut panel: Stateful<Div>, review: &Review,
        cx: &mut Context<Self>) -> Stateful<Div> {
        let Some(spaces) = &self.spaces else { return panel; };
        let disabled = !self.recovery_panel_ready() || spaces.ui.busy();
        panel = panel.child(div().id("ordinary.spaces.inventory.heading").role(Role::Heading)
            .text_xl().font_weight(FontWeight::BOLD).text_color(cx.theme().foreground)
            .child("Protected draft inventory"));
        if let Some(row) = review.selected.as_ref() {
            let selected = row.clone();
            panel = panel.child(div().rounded_lg().border_1().border_color(cx.theme().border)
                .p_3().flex().flex_col().gap_2()
                .child("Discard this exact protected recovery scope? Its text becomes unavailable for later recovery. Saved room content, the current editor and other protected scopes are retained.")
                .child(div().text_sm().text_color(cx.theme().muted_foreground).child(describe(row))))
                .child(Button::new("ordinary.spaces.recovery.inventory.confirm_discard").label("Confirm removal of this scope")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx|
                        this.apply_inventory(selected.clone(), false, w, cx))))
                .child(Button::new("ordinary.spaces.recovery.inventory.keep_scope").label("Keep this scope")
                    .on_activate(false, cx.listener(|this, _, _, cx| {
                        if let Some(State::Inventory(review)) = this.spaces.as_mut().and_then(|s| s.recovery.as_mut()) {
                            review.selected = None;
                            cx.notify();
                        }
                    })));
            return panel;
        }
        panel = panel.child("Protected recovery inventory for this profile. Only scope metadata is shown. Earlier text can be copied when its original local owner and page are still verified; an older revision cannot be restored to the editor. If Copy is unavailable, return to Spaces and open the matching current owned page before reviewing again.");
        if review.rows.is_empty() {
            panel = panel.child("No protected draft scopes are retained.");
        }
        if let Some(field) = review.filter.as_ref() {
            let apply = field.clone(); let clear = field.clone();
            panel = panel.child(Input::new(field).aria_label("Filter room name or scope").disabled(disabled))
                .child(Button::new("ordinary.spaces.inventory.filter").ghost().icon(IconName::Search).label("Apply filter")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| this.filter_inventory(&apply, false, w, cx))))
                .child(Button::new("ordinary.spaces.inventory.clear").label("Clear filter")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx| this.filter_inventory(&clear, true, w, cx))));
        }
        let matching: Vec<_> = review.rows.iter().enumerate().filter(|(_, row)| {
            // A library connection ID alone does not establish the original grant.
            // Only show a name for the currently verified owner and exact grant.
            let current = spaces.ui.draft_recovery_key(cx);
            let name = current.as_ref().filter(|key| same_grant(key, &row.key))
                .and_then(|_| spaces.ui.recovery_room_name(&row.key.membership)).unwrap_or("");
            review.query.is_empty() || name.to_lowercase().contains(&review.query)
                || describe(row).to_lowercase().contains(&review.query)
        }).collect();
        panel = panel.child("Press Enter to apply. Use Clear filter to show all scopes.")
            .child(format!("{} of {} scopes match", matching.len(), review.rows.len()));
        if matching.is_empty() && !review.rows.is_empty() { panel = panel.child("No scopes match this filter. Clear it to see all retained scopes."); }
        const PAGE_SIZE: usize = 5;
        let pages = matching.len().saturating_add(PAGE_SIZE - 1) / PAGE_SIZE;
        let page = review.page.min(pages.saturating_sub(1));
        if pages > 1 {
            panel = panel.child(format!("Scopes {}–{} of {}", page * PAGE_SIZE + 1,
                ((page + 1) * PAGE_SIZE).min(matching.len()), matching.len()))
                .child(Button::new("ordinary.spaces.recovery.inventory.previous").label("Previous scopes")
                    .on_activate(disabled || page == 0, cx.listener(move |this, _, w, cx| {
                        if !this.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
                        if let Some(State::Inventory(review)) = this.spaces.as_mut().and_then(|s| s.recovery.as_mut()) {
                            if review.selected.is_none() { review.page = review.page.saturating_sub(1); cx.notify(); }
                        }
                    })))
                .child(Button::new("ordinary.spaces.recovery.inventory.next").label("Next scopes")
                    .on_activate(disabled || page + 1 >= pages, cx.listener(move |this, _, w, cx| {
                        if !this.recovery_panel_ready() || !w.is_visible() || !w.is_window_active() { return; }
                        if let Some(State::Inventory(review)) = this.spaces.as_mut().and_then(|s| s.recovery.as_mut()) {
                            if review.selected.is_none() && review.page == page && page + 1 < pages { review.page += 1; cx.notify(); }
                        }
                    })));
        }
        for (index, row) in matching.into_iter().skip(page * PAGE_SIZE).take(PAGE_SIZE) {
            let removal = row.clone();
            let copy = row.clone();
            let can_copy = earlier_current(&spaces.ui, row, cx).is_some();
            let copy_guidance = if can_copy {
                "The matching current page is open. Copy checks the original grant and retained revision again."
            } else if row.key.page.is_none() {
                "Historical copy is unavailable for a new-note scope. Review it from the matching new-note editor if its original scope is still current."
            } else {
                "Historical copy requires the matching locally owned page, original grant and a newer current revision. The earlier revision must also still be retained."
            };
            panel = panel.child(div().w_full().rounded_lg().border_1().border_color(cx.theme().border)
                .p_3().flex().flex_col().gap_2()
                .child(div().text_sm().text_color(cx.theme().foreground).child(describe(row)))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(copy_guidance))
                .child(Button::new(("ordinary.spaces.recovery.inventory.copy", index)).ghost().icon(IconName::Copy).label("Copy earlier private draft")
                    .on_activate(disabled || !can_copy, cx.listener(move |this, _, w, cx|
                        this.apply_inventory(copy.clone(), true, w, cx))))
                .child(Button::new(("ordinary.spaces.recovery.inventory.cleanup", index)).ghost().label("Review removal of this scope")
                    .on_activate(disabled, cx.listener(move |this, _, w, cx|
                        this.select_inventory_cleanup(removal.clone(), w, cx)))));
        }
        panel.child(Button::new("ordinary.spaces.recovery.inventory.cancel").label("Keep inventory and return")
            .on_activate(false, cx.listener(|this, _, _, cx| {
                if let Some(spaces) = &mut this.spaces {
                    if matches!(spaces.recovery.as_ref(), Some(State::Inventory(_))) { spaces.recovery = None; }
                }
                cx.notify();
            })))
    }
}

#[cfg(test)]
mod inventory_filter_tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn inventory_completion_requires_its_own_operation() {
        let original = Arc::new(());
        let replacement = Arc::new(());
        assert!(inventory_operation_current(&Some(State::Working(original.clone())), &original));
        assert!(!inventory_operation_current(&Some(State::Working(replacement)), &original));
        assert!(!inventory_operation_current(&Some(State::Busy), &original));
        assert!(!inventory_operation_current(&None, &original));
    }
    #[::core::prelude::v1::test]
    fn name_binding_requires_original_grant_even_if_connection_is_reused() {
        let original = SpacesDraftKey { guest_grant: None, membership: "connection".into(), room: "room".into(), member: "member".into(),
            created_at: "created".into(), joined_at: "joined".into(), role: "owner".into(), page: None, revision: None };
        let mut other = original.clone();
        assert!(same_grant(&original, &other));
        other.joined_at = "regrant".into();
        assert!(!same_grant(&original, &other));
        other = original.clone(); other.room = "replacement".into();
        assert!(!same_grant(&original, &other));
        other = original.clone(); other.member = "other".into();
        assert!(!same_grant(&original, &other));
    }
}
