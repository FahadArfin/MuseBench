include!("ordinary_startup_sidebar_drag.rs");

fn sidebar_focus_target(key: &str, current: usize, count: usize) -> Option<usize> {
    if current >= count { return None; }
    match key {
        "home" => Some(0),
        "end" => Some(count - 1),
        "up" => Some(current.saturating_sub(1)),
        "down" => Some((current + 1).min(count - 1)),
        _ => None,
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn sidebar_chat_focus_clamps_to_the_visible_page_without_wrapping() {
    assert_eq!(sidebar_focus_target("home", 2, 4), Some(0));
    assert_eq!(sidebar_focus_target("end", 1, 4), Some(3));
    assert_eq!(sidebar_focus_target("up", 2, 4), Some(1));
    assert_eq!(sidebar_focus_target("down", 2, 4), Some(3));
    assert_eq!(sidebar_focus_target("down", 3, 4), Some(3));
    assert_eq!(sidebar_focus_target("up", 0, 4), Some(0));
    assert_eq!(sidebar_focus_target("end", 0, 0), None);
    assert_eq!(sidebar_focus_target("f2", 0, 4), None);
}

impl OrdinaryStartupView {
    pub(super) fn sidebar_key_row(
        &self,
        section: SidebarSection,
        id: String,
        owner: String,
        title: String,
        updated: Option<String>,
        row: Div,
        cx: &mut Context<Self>,
    ) -> Div {
        let token = self.saved.sidebar.collections.token();
        let generation = self.saved.generation.clone();
        let rendered = SidebarDrag {
            profile: self.saved.profile.clone(),
            active: self.selected.clone(),
            generation: generation.clone(),
            token: token.clone(),
            section: section.clone(),
            id: id.clone(),
            owner: owner.clone(),
            title: title.clone(),
            updated: updated.clone(),
        };
        let rendered_page = if self.sidebar_drag_ready() { rendered.page(self) } else { None };
        let row = match rendered_page.clone() {
            Some(page) => self.sidebar_drag_row(row, rendered.clone(), page, cx),
            None => row,
        };
        row.on_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
            let k = &event.keystroke;
            if k.modifiers.control
                || k.modifiers.platform
                || event.prefer_character_input
                || !w.is_window_active()
                || !w.is_visible()
                || super::shortcuts::native_composition()
            {
                return;
            }
            if !k.modifiers.alt && !k.modifiers.shift
                && !matches!(&section, SidebarSection::Projects)
                && matches!(k.key.as_str(), "up" | "down" | "home" | "end" | "f2")
            {
                let rows = &this.keyboard.chat_rows;
                let Some(at) = rows.iter().position(|r| r.listed == updated.is_some()
                    && r.id == id && r.project == owner && r.focus.is_focused(w)) else { return };
                w.prevent_default();
                cx.stop_propagation();
                if this.closing || this.opening || this.chat_selection_busy()
                    || this.saved.generation != generation || this.appearance.collapsed()
                    || this.chat_focus_active() || this.has_full_view()
                {
                    return;
                }
                if updated.is_some() && !token.as_ref().zip(this.saved.sidebar.collections.token().as_ref())
                    .is_some_and(|(a, b)| Arc::ptr_eq(a, b))
                {
                    return;
                }
                if let Some(next) = sidebar_focus_target(k.key.as_str(), at, rows.len()) {
                    if next != at {
                        rows[next].focus.focus(w, cx);
                        rows[next].anchor.scroll_to(w, cx);
                    }
                    return;
                }
                if event.is_held || this.busy() || this.section != Section::Code
                    || this.selected != this.saved.sidebar.active
                    || this.page_changed || this.project_page_changed
                    || this.navigation.reviewing_navigation() || this.organizing()
                    || this.gallery.open() || this.plan.open() || this.session_browser_open()
                    || this.workspace_tools_open() || this.context_review_open()
                    || this.schedule_runtime.present() || !this.navigation_owners().is_empty()
                {
                    return;
                }
                if this.chat_library.is_open() {
                    this.status = "Close chat search before reviewing another chat name.".into();
                    cx.notify();
                    return;
                }
                this.review_sidebar_rename(
                    Selection { project_id: owner.clone(), task_id: Some(id.clone()) },
                    title.clone(), updated.clone(), w, cx,
                );
                return;
            }
            if !k.modifiers.alt || !k.modifiers.shift || !matches!(k.key.as_str(), "up" | "down") {
                return;
            }
            w.prevent_default();
            cx.stop_propagation();
            let Some(page) = rendered_page.as_ref() else { return; };
            if event.is_held || !this.sidebar_drag_ready()
                || rendered.page(this).as_ref() != Some(page) {
                return;
            }
            if section != SidebarSection::Projects
                && !this.keyboard.chat_rows.iter().any(|row| row.listed == updated.is_some()
                    && row.id == id && row.project == owner && row.focus.is_focused(w))
            {
                return;
            }
            let Some(active) = this.saved.sidebar.active.clone() else {
                return;
            };
            let down = k.key == "down";
            let profile = this.saved.profile.clone();
            let root = this.saved.sidebar.active_project_root.clone();
            let mut pages = ReorderPages::capture(&this.saved.sidebar);
            let page = (*page).clone();
            let expected = rendered.clone();
            let expected_root = root.clone();
            let (section, id, owner, title, updated) = (
                section.clone(),
                id.clone(),
                owner.clone(),
                title.clone(),
                updated.clone(),
            );
            this.navigation.writing = true;
            this.loading = true;
            this.status = "Updating the sidebar order…".into();
            let read = cx.background_executor().spawn(async move {
                let d = Instant::now() + Duration::from_secs(12);
                let catalog = SavedSidebar::read(
                    profile.clone(),
                    &active.project_id,
                    active.task_id.as_deref(),
                    d,
                )?;
                if !catalog.owns_workspace(&profile, root.as_deref()) {
                    return Err(ColdComposerError::Stale);
                }
                catalog.verify_drag_page(&section, page.start, page.total, &page.rows)?;
                let Some(to) =
                    catalog.shift(&section, &id, &owner, &title, updated.as_deref(), down, d)?
                else {
                    return Ok(None);
                };
                let d = Instant::now() + Duration::from_secs(6);
                pages.follow_shift(&section, updated.is_some(), to);
                let saved = OrdinaryWorker::read_bootstrap_sidebar(profile.clone(), d)
                    .ok()
                    .flatten()
                    .ok_or(ColdComposerError::Unknown)?;
                let mut sidebar = serde_json::from_value::<Sidebar>(saved)
                    .map_err(|_| ColdComposerError::Unknown)?;
                if sidebar.active.as_ref() != Some(&active) || sidebar.active_project_root != root {
                    return Err(ColdComposerError::Unknown);
                }
                pages.refresh(profile, &mut sidebar).ok_or(ColdComposerError::Unknown)?;
                Ok(Some((sidebar, to)))
            });
            cx.spawn_in(w, async move |view, cx| {
                let result = read.await;
                let _ = view.update_in(cx, |view, _, cx| {
                    view.loading = false;
                    view.navigation.writing = false;
                    view.status = match result {
                        Ok(Some((sidebar, to))) if
                            Arc::ptr_eq(&expected.profile, &view.saved.profile)
                                && expected.generation == view.saved.generation
                                && expected.active == view.selected
                                && expected.active == view.saved.sidebar.active
                                && expected_root == view.saved.sidebar.active_project_root => {
                            view.saved.sidebar = sidebar;
                            format!("Moved to sidebar position {}.", to + 1)
                        }
                        Ok(Some(_)) => {
                            // The durable move completed, but its original
                            // workspace is no longer the visible owner.
                            view.navigation.unknown = true;
                            "Reopen this workspace to verify the saved order.".into()
                        }
                        Ok(None) => "Already at the first or last position.".into(),
                        Err(ColdComposerError::Unknown) => {
                            view.navigation.unknown = true;
                            "Reopen this workspace to verify the saved order.".into()
                        }
                        Err(_) => {
                            "The sidebar changed or is busy. Refresh the list and try again.".into()
                        }
                    };
                    cx.notify();
                });
            })
            .detach();
            cx.notify();
        }))
    }
}
