fn short_name(text: &str, fallback: &str) -> String {
    let mut cleaned = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if cleaned.is_empty() { return fallback.into(); }
    if let Some((byte, _)) = cleaned.char_indices().nth(80) {
        cleaned.truncate(byte);
        cleaned.push('…');
    }
    cleaned
}

fn activity_time(stamp: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(stamp).map_or_else(
        |_| stamp.to_owned(),
        |v| v.with_timezone(&chrono::Local).format("%b %-d, %H:%M").to_string(),
    )
}

impl OrdinaryStartupView {
    fn activity_row_keyboard(&self, row: &ActivityRowFocus, running: bool, event: &KeyDownEvent,
        w: &mut Window, cx: &mut Context<Self>) -> bool {
        let key = &event.keystroke;
        if !w.is_visible() || !w.is_window_active() || key.modifiers.control || key.modifiers.alt
            || key.modifiers.shift || key.modifiers.platform || super::super::shortcuts::native_composition()
            || !row.focus.is_focused(w) || !self.notices.inbox.row_current(row, running, &self.saved.profile, &self.saved.generation) { return false; }
        if self.notices.inbox.move_row_focus(row, key.key.as_str(), w, cx) {
            w.prevent_default();
            cx.stop_propagation();
            return true;
        }
        false
    }

    pub(in crate::ordinary_startup_view) fn activity_inbox_controls(
        &self, busy: bool, w: &mut Window, cx: &mut Context<Self>,
    ) -> Div {
        let inbox = &self.notices.inbox;
        let mut active: Vec<_> = self.held_chat_activity().into_iter()
            .filter(|row| row["runId"].is_string()).collect();
        let command = self.navigation.activity_project_stop();
        let count = active.len() + usize::from(command.is_some());
        let visible_snapshot=inbox.snapshot.as_ref().filter(|s|inbox.snapshot_owned(s,&self.saved.profile,&self.saved.generation));
        let recent = visible_snapshot.map(|s| s.rows()).unwrap_or_default();
        let unread = recent.iter().filter(|r| r.read_at.is_none()).count();
        let mut title = if inbox.visible { "Hide activity" } else { "Activity" }.to_owned();
        if count > 0 { title.push_str(&format!(" · {count} active")); }
        if unread > 0 { title.push_str(&format!(" · {unread} unread")); }
        let mut panel = div().flex().flex_col().gap_1().child(
            Button::new("ordinary.activity.toggle").label(title).on_activate(
                inbox.opening(), cx.listener(|this, _, w, cx| {
                    let running = this.navigation.activity_project_stop().is_some()
                        || this.held_chat_activity().iter().any(|r| r["runId"].is_string());
                    let inbox = &mut this.notices.inbox;
                    inbox.visible = !inbox.visible;
                    if inbox.visible {
                        inbox.running = running;
                        inbox.start = 0;
                        inbox.notice.clear();
                        this.load_activity(w, cx);
                    }
                    cx.notify();
                }),
            ),
        );
        if !inbox.visible { inbox.row_focus.borrow_mut().clear(); *inbox.project_focus.borrow_mut() = None; return panel; }
        panel = panel.max_w(px(460.));
        let blocked = self.chat_selection_busy() || self.navigation.writing || inbox.opening();
        let tabs = div().flex().flex_wrap().gap_1()
            .child(Button::new("ordinary.activity.running").label(format!("Running ({count})"))
                .on_activate(inbox.opening() || inbox.running, cx.listener(|this, _, _, cx| {
                    this.notices.inbox.running = true;
                    cx.notify();
                })))
            .child(Button::new("ordinary.activity.recent").label(format!("Recent ({})", recent.len()))
                .on_activate(inbox.opening() || !inbox.running, cx.listener(|this, _, w, cx| {
                    this.notices.inbox.running = false;
                    this.load_activity(w, cx);
                    cx.notify();
                })));
        panel = panel.child(tabs);
        panel = panel.child("Focus an activity row and use Up, Down, Home or End. Tab reaches its actions.");
        if inbox.request_notice {
            panel = panel.child("Some live requests could not be saved. Check the running chats.");
        }
        if inbox.running {
            if command.as_ref().is_none_or(|command|command.load(std::sync::atomic::Ordering::Acquire)) {
                inbox.retire_project_stop_focus(&self.saved.profile,&self.saved.generation,self.selected.clone(),w,cx);
            }
            if count == 0 { inbox.row_handles(&self.saved.profile, &self.saved.generation, &[], &self.keyboard.tools_scroll, w, cx); return panel.child("No work is running."); }
            if let Some(command) = command {
                use std::sync::atomic::Ordering;
                let owner = self.selected.clone();
                let title = owner.as_ref().and_then(|owner| {
                    self.saved.sidebar.known_tasks().find(|t|
                        t.project_id == owner.project_id && Some(&t.id) == owner.task_id.as_ref())
                }).map(|t| short_name(&t.title, "New chat")).unwrap_or_else(|| "Current chat".into());
                panel = panel.child(format!("{title} · Project command"));
                if command.load(Ordering::Acquire) {
                    panel = panel.child("Stopping the project command…");
                } else {
                    let focus = inbox.project_stop_focus(&command, cx);
                    panel = panel.child(Button::new("ordinary.activity.project.stop").track_focus(&focus)
                        .label("Stop project command").accessibility_label(format!("Stop project command: {title}"))
                        .on_activate(false, cx.listener(move |this, _, _, cx| {
                            if !this.notices.inbox.visible || !this.notices.inbox.running || this.notices.inbox.opening()
                                || this.selected != owner || this.navigation.activity_project_stop()
                                .is_none_or(|live| !Arc::ptr_eq(&live, &command)) { return; }
                            this.navigation.stop_project_command(&command);
                            this.status = "Stopping the project command…".into();
                            cx.notify();
                        })));
                }
            }
            if active.is_empty() { inbox.row_handles(&self.saved.profile, &self.saved.generation, &[], &self.keyboard.tools_scroll, w, cx); return panel; }
            // Keep attention requests first without changing the order within each group.
            active.sort_by_key(|row| match row["pendingKind"].as_str() {
                Some("approval") => 0,
                Some("input") => 1,
                _ => 2,
            });
            let active: Vec<_> = active.into_iter().filter(|row| row["projectId"].is_string() && row["taskId"].is_string()).collect();
            let keys: Vec<_> = active.iter().map(|row| format!("running:{:?}:{:?}:{:?}", row["projectId"], row["taskId"], row["runId"])).collect();
            let handles = inbox.row_handles(&self.saved.profile, &self.saved.generation, &keys, &self.keyboard.tools_scroll, w, cx);
            for (row, row_focus) in active.into_iter().zip(handles) {
                let (Some(project), Some(task)) = (row["projectId"].as_str(), row["taskId"].as_str())
                    else { continue; };
                let title = self.saved.sidebar.known_tasks()
                    .find(|t| t.id == task && t.project_id == project)
                    .map(|t| short_name(&t.title, "New chat")).unwrap_or_else(|| short_name(task, "Chat"));
                let name = self.saved.sidebar.projects.iter().find(|p| p.id == project)
                    .map(|p| short_name(&p.name, "Project")).unwrap_or_else(|| short_name(project, "Project"));
                let label = match row["pendingKind"].as_str() {
                    Some("input") => "Needs a response",
                    Some("approval") => "Needs approval",
                    _ => "Running",
                };
                let selected = row["selected"] == true;
                let action = if selected { "Current chat" } else { "Open chat" };
                let target = row.clone();
                let description = format!("{title}, {name}, {label}");
                let open_label = format!("{action}: {title}, {name}, {label}");
                let keyboard = row_focus.clone();
                let action_row = row_focus.clone();
                panel = panel.child(div().id(SharedString::from(format!("ordinary.activity.running-row.{}", row_focus.key)))
                    .role(Role::Group).aria_label(description).focusable().tab_stop(true)
                    .track_focus(&row_focus.focus).anchor_scroll(Some(row_focus.anchor.clone()))
                    .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
                    .on_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
                        this.activity_row_keyboard(&keyboard, true, event, w, cx);
                    }))
                    .flex().flex_col().gap_1()
                    .child(format!("{title} · {name} · {label}"))
                    .child(Button::new(SharedString::from(format!("ordinary.activity.running.{task}"))).track_focus(&row_focus.open_focus)
                        .label(action).accessibility_label(open_label)
                        .on_activate(blocked || selected, cx.listener(move |this, _, w, cx| {
                            if !this.notices.inbox.row_current(&action_row, true, &this.saved.profile, &this.saved.generation)
                                || !this.held_chat_activity().iter().any(|r| r == &target) { return; }
                            let (Some(project), Some(task)) = (target["projectId"].as_str(), target["taskId"].as_str())
                                else { return; };
                            this.navigate_saved(navigation::Action::Task(project.into(), task.into()), w, cx);
                            if this.navigation.writing { this.notices.inbox.visible = false; }
                            cx.notify();
                        }))));
            }
            return panel.child("Use the stop controls in the chat or sidebar to stop a run.");
        }

        *inbox.project_focus.borrow_mut() = None;
        let mut toolbar = div().flex().flex_wrap().gap_1().child(
            Button::new("ordinary.activity.refresh").label(if inbox.reading { "Refreshing…" } else { "Refresh" })
                .on_activate(inbox.reading || inbox.opening() || self.workspace_read_pending(), cx.listener(|this, _, w, cx| {
                    this.notices.inbox.notice.clear();
                    this.load_activity(w, cx);
                    cx.notify();
                })),
        );
        if let Some(snapshot) = visible_snapshot.cloned() {
            let filter_snapshot=snapshot.clone();
            toolbar = toolbar.child(Button::new("ordinary.activity.filter-unread")
                .label(if inbox.unread_only { "Show all events".to_owned() } else { format!("Unread only ({unread})") })
                .on_activate(inbox.opening(), cx.listener(move |this, _, _, cx| {
                    let inbox = &mut this.notices.inbox;
                    if !inbox.current(&filter_snapshot,&this.saved.profile,&this.saved.generation) { return; }
                    inbox.unread_only = !inbox.unread_only;
                    inbox.start = 0;
                    cx.notify();
                })));
            toolbar = toolbar.child(Button::new("ordinary.activity.all").label("Mark all read")
                .on_activate(blocked || unread == 0, cx.listener(move |this, _, w, cx| {
                    let ids = snapshot.rows().iter().filter(|r| r.read_at.is_none()).map(|r| r.id.clone()).collect();
                    this.save_activity(snapshot.clone(), ids, true, false, w, cx);
                })));
        }
        panel = panel.child(toolbar);
        if !inbox.notice.is_empty() {
            panel = panel.child(div().id("ordinary.activity.status").role(Role::Status).child(inbox.notice.clone()));
        }
        let Some(snapshot) = visible_snapshot else { inbox.row_handles(&self.saved.profile, &self.saved.generation, &[], &self.keyboard.tools_scroll, w, cx); return panel; };
        panel = panel.child("Ctrl+Shift+U opens the next unread, non-archived chat in this recent activity snapshot. It is marked read only after the chat opens and is confirmed.");
        if recent.is_empty() {
            inbox.row_handles(&self.saved.profile, &self.saved.generation, &[], &self.keyboard.tools_scroll, w, cx);
            return panel.child("Completed work and requests for attention will appear here.");
        }
        // Preserve the native row index for open and acknowledgement after filtering.
        let recent: Vec<_> = recent.iter().enumerate()
            .filter(|(_, r)| !inbox.unread_only || r.read_at.is_none()).collect();
        if recent.is_empty() { inbox.row_handles(&self.saved.profile, &self.saved.generation, &[], &self.keyboard.tools_scroll, w, cx); return panel.child("No unread activity in recent events."); }
        let start = inbox.start.min((recent.len() - 1) / PAGE * PAGE);
        let end = (start + PAGE).min(recent.len());
        if recent.len() > PAGE {
            let newer_snapshot=snapshot.clone(); let older_snapshot=snapshot.clone();
            panel = panel.child(div().flex().flex_wrap().gap_1().items_center()
                .child(Button::new("ordinary.activity.newer").label("Newer").on_activate(
                    inbox.opening() || start == 0, cx.listener(move |this, _, _, cx| {
                        let inbox = &mut this.notices.inbox;
                        if !inbox.current(&newer_snapshot,&this.saved.profile,&this.saved.generation) { return; }
                        inbox.start = inbox.start.saturating_sub(PAGE);
                        cx.notify();
                    })))
                .child(format!("{}–{} of {}", start + 1, end, recent.len()))
                .child(Button::new("ordinary.activity.older").label("Older").on_activate(
                    inbox.opening() || end == recent.len(), cx.listener(move |this, _, _, cx| {
                        let inbox = &mut this.notices.inbox;
                        if !inbox.current(&older_snapshot,&this.saved.profile,&this.saved.generation) { return; }
                        if inbox.snapshot.as_ref().is_some_and(|s| inbox.start + PAGE < s.rows().iter()
                            .filter(|r| !inbox.unread_only || r.read_at.is_none()).count()) {
                            inbox.start += PAGE;
                        }
                        cx.notify();
                    }))));
        }
        let visible = &recent[start..end];
        let keys: Vec<_> = visible.iter().map(|(_, row)| format!("recent:{:?}:{:?}:{:?}", row.id, row.project_id, row.task_id)).collect();
        let handles = inbox.row_handles(&self.saved.profile, &self.saved.generation, &keys, &self.keyboard.tools_scroll, w, cx);
        for ((index, row), row_focus) in visible.iter().copied().zip(handles) {
            let set = snapshot.clone();
            let mark_row = row_focus.clone();
            let open = snapshot.clone();
            let open_row = row_focus.clone();
            let mark = row.read_at.is_none();
            let id = row.id.clone();
            let prefix = if mark { "Unread · " } else { "" };
            let title = short_name(&row.title, "New chat");
            let project = short_name(&row.project_name, "Project");
            let archived = if row.archived { " · Archived" } else { "" };
            let details = format!("{prefix}{} · {}{archived}", row.label, activity_time(&row.at));
            let description = format!("{title}, {project}, {details}");
            let mark_label = format!("{}: {title}, {project}", if mark { "Mark read" } else { "Mark unread" });
            let open_label = format!("{}: {title}, {project}", if row.archived { "Read archived chat" } else { "Open chat" });
            let buttons = div().flex().flex_wrap().gap_1()
                .child(Button::new(SharedString::from(format!("ordinary.activity.mark.{}", row.id))).track_focus(&row_focus.mark_focus)
                    .label(if mark { "Mark read" } else { "Mark unread" }).accessibility_label(mark_label)
                    .on_activate(blocked, cx.listener(move |this, _, w, cx| {
                        if this.notices.inbox.recent_row_current(&mark_row, &this.saved.profile, &this.saved.generation, &set, index) {
                            this.save_activity(set.clone(), vec![id.clone()], mark, false, w, cx);
                        }
                    })))
                .child(Button::new(SharedString::from(format!("ordinary.activity.open.{}", row.id))).track_focus(&row_focus.open_focus)
                    .label(if row.archived { "Read archived chat" } else { "Open chat" }).accessibility_label(open_label)
                    .on_activate(blocked || (row.archived && busy), cx.listener(move |this, _, w, cx| {
                        if this.notices.inbox.recent_row_current(&open_row, &this.saved.profile, &this.saved.generation, &open, index) {
                            this.open_activity_event(open.clone(), index, w, cx);
                        }
                    })));
            let keyboard = row_focus.clone();
            panel = panel.child(div().id(SharedString::from(format!("ordinary.activity.row.{}", row.id)))
                .role(Role::Group).aria_label(description).focusable().tab_stop(true)
                .track_focus(&row_focus.focus).anchor_scroll(Some(row_focus.anchor.clone()))
                .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
                .on_key_down(cx.listener(move |this, event: &KeyDownEvent, w, cx| {
                    this.activity_row_keyboard(&keyboard, false, event, w, cx);
                }))
                .flex().flex_col().gap_1().py_1()
                .child(format!("{title} · {project}"))
                .child(details)
                .child(buttons));
        }
        panel.child("Up to 200 recent events from the past 30 days")
    }
}
