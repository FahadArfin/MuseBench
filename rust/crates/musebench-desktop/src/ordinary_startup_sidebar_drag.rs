// A typed in-window drag never accepts text, files or a foreign row ID.
#[derive(Clone)]
struct SidebarDrag {
    profile: Arc<OrdinaryProfile>,
    active: Option<Selection>,
    generation: String,
    token: Option<Arc<SidebarSection>>,
    section: SidebarSection,
    id: String,
    owner: String,
    title: String,
    updated: Option<String>,
}

impl SidebarDrag {
    fn endpoint(&self) -> (&str, &str, &str, Option<&str>) {
        (&self.id, &self.owner, &self.title, self.updated.as_deref())
    }

    fn position(&self, view: &OrdinaryStartupView) -> Option<(usize, usize)> {
        let sidebar = &view.saved.sidebar;
        let current_list = match (&self.token, sidebar.collections.token(&self.section)) {
            (None, None) => true,
            (Some(old), Some(new)) => Arc::ptr_eq(old, &new),
            _ => false,
        };
        if !Arc::ptr_eq(&self.profile, &view.saved.profile)
            || self.generation != view.saved.generation || self.active != view.selected
            || !current_list
        {
            return None;
        }
        if self.section == SidebarSection::Projects {
            let at = sidebar.projects.iter().position(|p|
                p.id == self.id && p.id == self.owner && p.name == self.title)?;
            return Some((at, sidebar.projects.len()));
        }
        let listed = view.section_rows(&self.section);
        let stamp = self.updated.as_ref()?;
        if self.token.as_deref() != Some(&self.section) { return None; }
        let at = listed.iter().position(|r| r.project_id == self.owner && r.id == self.id
            && r.title == self.title && r.updated_at == *stamp)?;
        Some((at, listed.len()))
    }
}

#[derive(Clone, PartialEq, Eq)]
struct SidebarDragPage {
    start: usize,
    total: Option<usize>,
    rows: Vec<(String, String, String, Option<String>)>,
}

impl SidebarDrag {
    fn page(&self, view: &OrdinaryStartupView) -> Option<SidebarDragPage> {
        self.position(view)?;
        let sidebar = &view.saved.sidebar;
        let listed = view.section_rows(&self.section);
        let (start, total, rows) = if self.section == SidebarSection::Projects {
            let (start, total) = sidebar.project_page.as_ref()
                .map_or((0, sidebar.projects.len()), |p| (p.start, p.total));
            (start, Some(total), sidebar.projects.iter()
                .map(|p| (p.id.clone(), p.id.clone(), p.name.clone(), None)).collect())
        } else if self.updated.is_some() {
            let (section, start) = sidebar.collections.pages().into_iter().find(|(s,_)| s == &self.section)?;
            if section != self.section { return None; }
            (start, None, listed.iter().map(|r| (
                r.id.clone(), r.project_id.clone(), r.title.clone(), Some(r.updated_at.clone())
            )).collect())
        } else { return None; };
        Some(SidebarDragPage { start, total, rows })
    }
}

#[derive(Clone)]
struct ReviewedSidebarDrag {
    row: SidebarDrag,
    page: SidebarDragPage,
    gesture: Arc<std::sync::Mutex<Option<SidebarDragGesture>>>,
}

#[derive(Clone)]
struct SidebarDragGesture {
    view: WeakEntity<SidebarDragLabel>,
    scrolling: Arc<std::sync::atomic::AtomicBool>,
}

impl SidebarDragGesture {
    fn current(&self, source: &ReviewedSidebarDrag) -> bool {
        // GPUI's active drag owns this exact preview entity. The weak
        // handle expires when the drag ends, and another gesture starting
        // from the same row replaces the stored identity as well.
        self.view.is_upgradable()
            && source.gesture.lock().ok().is_some_and(|held|
                held.as_ref().is_some_and(|held| held.view == self.view))
    }
}

impl ReviewedSidebarDrag {
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        self.row.page(view).as_ref() == Some(&self.page)
    }

    fn verify_catalog(&self, catalog: &SavedSidebar) -> Result<(), ColdComposerError> {
        catalog.verify_drag_page(&self.row.section, self.page.start, self.page.total, &self.page.rows)
    }
}

#[derive(Clone)]
struct SidebarCrossDrop {
    section: SidebarSection,
    anchor: Option<(ReviewedSidebarDrag, bool)>,
}

impl SidebarCrossDrop {
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        self.anchor.as_ref().is_none_or(|(anchor, _)| anchor.current(view))
    }

    fn before(&self, catalog: &SavedSidebar) -> Result<Option<String>, ColdComposerError> {
        let Some((anchor, after)) = &self.anchor else { return Ok(None) };
        anchor.verify_catalog(catalog)?;
        // A project header chooses that project's chat list, without treating the
        // project ID as a chat anchor. The destination review shows the position.
        if anchor.row.section == SidebarSection::Projects { return Ok(None); }
        let mut rows = catalog.rows(&self.section);
        rows.find(|(id, _, _)| *id == anchor.row.id).ok_or(ColdComposerError::Stale)?;
        if *after {
            Ok(rows.find(|(id, _, _)| Some(*id) != catalog.task()).map(|(id, _, _)| id.to_owned()))
        } else {
            Ok(Some(anchor.row.id.clone()))
        }
    }
}

struct SidebarDragLabel;

// A same-list change should not navigate the active conversation or reset
// paged views. Re-read the original page offsets against the committed order.
struct ReorderPages {
    projects: Option<usize>,
    chats: Option<usize>,
    collections: Vec<(SidebarSection, usize)>,
}

impl ReorderPages {
    fn capture(sidebar: &Sidebar) -> Self {
        Self {
            projects: sidebar.project_page.as_ref().map(|p| p.start),
            chats: sidebar.chat_page.as_ref().map(|p| p.start),
            collections: sidebar.collections.pages(),
        }
    }

    // The keyboard move can cross a page boundary. Keep unrelated sections
    // at their current offsets and follow the moved row into its new page.
    fn follow_shift(&mut self, section: &SidebarSection, listed: bool, position: usize) {
        if listed {
            self.collections.retain(|(s,_)| s != section);
            self.collections.push((section.clone(), position));
        } else if *section == SidebarSection::Projects {
            if self.projects.is_some() {
                self.projects = Some(position - position % 100);
            }
        } else if self.chats.is_some() {
            self.chats = Some(position - position % 100);
        }
    }

    fn refresh(self, profile: Arc<OrdinaryProfile>, sidebar: &mut Sidebar) -> Option<()> {
        let active = sidebar.active.clone()?;
        let deadline = Instant::now() + READ_BUDGET;
        if let Some(start) = self.projects {
            let rows = OrdinaryWorker::read_bootstrap_project_page(profile.clone(), None, start, None, deadline).ok()??;
            sidebar.install_project_page(serde_json::from_value(rows).ok()?, Some(&active.project_id));
        }
        if let Some(start) = self.chats {
            let rows = OrdinaryWorker::read_bootstrap_task_page(profile.clone(), &active.project_id, None, start, None, deadline).ok()??;
            sidebar.replace_visible_tasks(serde_json::from_value(rows).ok()?, active.task_id.as_deref());
        }
        for (section, start) in self.collections {
            let page = musebench_platform::ordinary_profile::SidebarCollection::containing(
                profile.clone(), section, start, deadline).ok()?;
            sidebar.collections.restore(page);
        }
        Some(())
    }
}

impl gpui_kit::Render for SidebarDragLabel {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div().bg(cx.theme().background).border_1().border_color(cx.theme().border)
            .p_2().child("Drop on a list or row to review the move")
    }
}

impl OrdinaryStartupView {
    fn sidebar_drag_ready(&self) -> bool {
        self.section == Section::Code && !self.closing && !self.opening && !self.busy()
            && !self.chat_selection_busy() && !self.has_full_view() && !self.chat_focus_active()
            && !self.appearance.collapsed() && !self.navigation.reviewing_navigation()
            && !self.schedule_runtime.present() && self.navigation_owners().is_empty()
            && self.selected.is_some() && self.selected == self.saved.sidebar.active
            && !self.page_changed && !self.project_page_changed && self.saved.sidebar.collections.settled()
            && !self.session_browser_open() && !self.gallery.open() && !self.workspace_tools_open()
            && !self.plan.open() && !self.context_review_open() && !self.chat_library.is_open()
    }

    fn sidebar_drag_row(&self, row: Div, item: SidebarDrag, page: SidebarDragPage, cx: &mut Context<Self>) -> Div {
        let Some((at, count)) = item.position(self) else { return row };
        let can_drag = count >= 2 || item.section != SidebarSection::Projects;
        let key = format!("{:?}.{}", item.section, item.id);
        let item = ReviewedSidebarDrag {
            row: item, page, gesture: Default::default(),
        };
        let before = item.clone();
        let mut target = div().id(SharedString::from(format!("ordinary.sidebar.before.{key}")))
            .flex().items_center().min_w_0();
        if can_drag {
            target = target.child(div().id(SharedString::from(format!("ordinary.sidebar.drag.{key}")))
                .role(Role::Label).aria_label(format!("Drag to move or reorder {}", item.row.title))
                .cursor_pointer().p_1().child("\u{28bf}")
                .on_drag(item.clone(), |source, _, _, cx| {
                    let label = cx.new(|_| SidebarDragLabel);
                    if let Ok(mut held) = source.gesture.lock() {
                        *held = Some(SidebarDragGesture {
                            view: label.downgrade(),
                            scrolling: Default::default(),
                        });
                    }
                    label
                }));
        }
        let target = target.child(div().min_w_0().flex_1().child(row))
            .on_drop(cx.listener(move |view, source: &ReviewedSidebarDrag, w, cx| {
                view.review_sidebar_drop(source, &before, false, w, cx);
            }));
        let mut group = div().min_w_0().flex().flex_col().child(target);
        if can_drag && at + 1 == count {
            group = group.child(div().id(SharedString::from(format!("ordinary.sidebar.after.{key}")))
                .aria_label("Drop after this row").h(px(10.)).w_full()
                .drag_over::<ReviewedSidebarDrag>(|style, _, _, cx| style.bg(cx.theme().primary))
                .on_drop(cx.listener(move |view, source: &ReviewedSidebarDrag, w, cx| {
                    view.review_sidebar_drop(source, &item, true, w, cx);
                })));
        }
        group
    }

    fn review_sidebar_drop(&mut self, source: &ReviewedSidebarDrag, anchor: &ReviewedSidebarDrag, after: bool,
        w: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar_drag_ready() || !w.is_window_active() || !w.is_visible() { return; }
        if source.row.section != anchor.row.section {
            let section = if anchor.row.section == SidebarSection::Projects {
                SidebarSection::Chats(anchor.row.id.clone())
            } else { anchor.row.section.clone() };
            self.review_sidebar_cross_drop(source, SidebarCrossDrop {
                section, anchor: Some((anchor.clone(), after)),
            }, w, cx);
            return;
        }
        if source.row.updated.is_some() != anchor.row.updated.is_some() { return; }
        if source.page != anchor.page || source.row.page(self).as_ref() != Some(&source.page) { return; }
        let Some((from, count)) = source.row.position(self) else { return };
        let Some((to, total)) = anchor.row.position(self) else { return };
        if count != total || (after && to + 1 != count) || from == to || (!after && from + 1 == to) {
            return;
        }
        let Some(active) = self.selected.clone() else { return };
        let source = source.clone();
        let anchor = anchor.clone();
        let worker_source = source.clone();
        let worker_anchor = anchor.clone();
        self.loading = true;
        self.status = "Checking the saved sidebar position…".into();
        let read = cx.background_executor().spawn(async move {
            let catalog = Arc::new(SavedSidebar::read(worker_source.row.profile.clone(),
                &active.project_id, active.task_id.as_deref(), Instant::now() + Duration::from_secs(15))?);
            let review = catalog.review_reorder(worker_source.row.section.clone(),
                worker_source.row.endpoint(), worker_anchor.row.endpoint(), after,
                worker_source.page.start, worker_source.page.total, &worker_source.page.rows)?;
            Ok::<_, ColdComposerError>((catalog, Arc::new(review)))
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = read.await;
            let expiry = view.update_in(cx, |view, _, cx| {
                view.loading = false;
                cx.notify();
                if !view.sidebar_drag_ready() || source.row.position(view) != Some((from, count))
                    || source.row.page(view).as_ref() != Some(&source.page)
                    || anchor.row.position(view) != Some((to, total)) {
                    if view.status == "Checking the saved sidebar position…" {
                        view.status = "The sidebar changed. Drag the row again.".into();
                    }
                    return None;
                }
                let Ok((catalog, review)) = result else {
                    view.status = "The position could not be verified. Refresh the list and try again.".into();
                    return None;
                };
                let expiry = (review.expires(), Arc::downgrade(&review));
                let panel = Organizer {
                    catalog, generation: source.row.generation, section: source.row.section,
                    page: review.position() / ORGANIZER_PAGE, choosing_project: false, review: Some(review),
                };
                if !panel.owns_selection(view) {
                    view.status = "The workspace changed. Reopen it to review the order.".into();
                    return None;
                }
                view.navigation.organizer = Some(panel);
                view.status = "Review the move before saving.".into();
                Some(expiry)
            });
            if let Ok(Some((until, weak))) = expiry {
                cx.background_executor().timer(until.saturating_duration_since(Instant::now())).await;
                let _ = view.update_in(cx, |view, _, cx| {
                    let Some(review) = weak.upgrade() else { return };
                    if view.navigation.organizer.as_ref().and_then(|p| p.review.as_ref())
                        .is_some_and(|r| Arc::ptr_eq(r, &review)) {
                        view.dismiss_organizer();
                        view.status = "The move review expired. Drag the row again.".into();
                        cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }
    pub(super) fn sidebar_drag_scroll(&self, sidebar: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        sidebar.on_drag_move(cx.listener(|view, event: &gpui::DragMoveEvent<ReviewedSidebarDrag>, w, cx| {
            let Some(source) = event.dragged_item().downcast_ref::<ReviewedSidebarDrag>().cloned() else { return; };
            let Some(gesture) = source.gesture.lock().ok().and_then(|held| held.clone()) else { return; };
            if !view.sidebar_drag_ready() || !source.current(view) || !gesture.current(&source)
                || gesture.scrolling.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            if !view.scroll_sidebar_drag(w, cx) { return; }
            gesture.scrolling.store(true, std::sync::atomic::Ordering::Relaxed);
            cx.spawn_in(w, async move |view, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(40)).await;
                    let scrolling = view.update_in(cx, |view, w, cx| {
                        cx.has_active_drag() && gesture.current(&source)
                            && view.sidebar_drag_ready() && source.current(view)
                            && view.scroll_sidebar_drag(w, cx)
                    });
                    if !matches!(scrolling, Ok(true)) { break; }
                }
                gesture.scrolling.store(false, std::sync::atomic::Ordering::Relaxed);
            }).detach();
        }))
    }

    fn scroll_sidebar_drag(&self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if !w.is_window_active() || !w.is_visible() { return false; }
        let scroll = &self.keyboard.sidebar_scroll;
        let bounds = scroll.bounds();
        let pointer = w.mouse_position();
        if !bounds.contains(&pointer) { return false; }
        let edge = gpui::px(32.).min(bounds.size.height * (1. / 3.));
        let mut offset = scroll.offset();
        let prior = offset.y;
        if pointer.y < bounds.top() + edge {
            offset.y = (offset.y + gpui::px(12.)).min(gpui::px(0.));
        } else if pointer.y > bounds.bottom() - edge {
            offset.y = (offset.y - gpui::px(12.)).max(-scroll.max_offset().y);
        }
        if offset.y == prior { return false; }
        scroll.set_offset(offset);
        cx.notify();
        true
    }

    pub(super) fn sidebar_collection_drop_target(&self, button: Button, section: SidebarSection,
        cx: &mut Context<Self>) -> Div {
        div().child(button).on_drop(cx.listener(move |view, source: &ReviewedSidebarDrag, w, cx| {
            view.review_sidebar_cross_drop(source, SidebarCrossDrop { section: section.clone(), anchor: None }, w, cx);
        }))
    }

    fn review_sidebar_cross_drop(&mut self, source: &ReviewedSidebarDrag, target: SidebarCrossDrop,
        w: &mut Window, cx: &mut Context<Self>) {
        if !self.sidebar_drag_ready() || !w.is_window_active() || !w.is_visible()
            || !source.current(self) || !target.current(self) { return; }
        if source.row.section == SidebarSection::Projects {
            self.status = "Project rows can only be reordered in Projects.".into();
            cx.notify();
            return;
        }
        let Some(active) = self.selected.clone() else { return };
        // Dropping onto the header of the same list means append to that
        // list. Reorder it through the same exact-row review as a row drop,
        // even when the dragged row isn't the active conversation.
        let append_in_place = target.anchor.is_none() && target.section == source.row.section;
        if !append_in_place && (active.project_id != source.row.owner
            || active.task_id.as_deref() != Some(source.row.id.as_str())) {
            self.status = "Open the chat before dragging it to another list.".into();
            cx.notify();
            return;
        }
        let source = source.clone();
        let read_source = source.clone();
        let read_target = target.clone();
        let moving = matches!(&target.section, SidebarSection::Chats(project) if *project != active.project_id);
        self.loading = true;
        self.status = "Reviewing the destination and saved sidebar…".into();
        let read = cx.background_executor().spawn(async move {
            let catalog = Arc::new(SavedSidebar::read(read_source.row.profile.clone(),
                &active.project_id, active.task_id.as_deref(), Instant::now() + Duration::from_secs(15))
                .map_err(|e| (e, None))?);
            read_source.verify_catalog(&catalog).map_err(|e| (e, None))?;
            let review = if append_in_place {
                let (id, title, owner) = catalog.rows(&read_target.section).last()
                    .ok_or((ColdComposerError::Stale, None))?;
                catalog.review_reorder(read_target.section.clone(), read_source.row.endpoint(),
                    (id, owner, title, None), true, read_source.page.start,
                    read_source.page.total, &read_source.page.rows).map_err(|e| (e, None))?
            } else {
                let before = read_target.before(&catalog).map_err(|e| (e, None))?;
                catalog.review_with_reason(read_target.section, before.as_deref(),
                    Instant::now() + Duration::from_secs(60))?
            };
            Ok::<_, (ColdComposerError, Option<&'static str>)>((catalog, Arc::new(review)))
        });
        cx.spawn_in(w, async move |view, cx| {
            let result = read.await;
            let expiry = view.update_in(cx, |view, _, cx| {
                view.loading = false;
                cx.notify();
                if !view.sidebar_drag_ready() || !source.current(view) || !target.current(view) {
                    view.status = "The sidebar changed. Drag the chat again.".into();
                    return None;
                }
                let (catalog, review) = match result {
                    Ok(result) => result,
                    Err((ColdComposerError::Unsupported, Some(reason))) if moving => {
                        view.status = format!("This chat cannot move to another project. {reason}");
                        return None;
                    }
                    Err(_) => {
                        view.status = "The destination could not be verified or the chat is already there.".into();
                        return None;
                    }
                };
                let expiry = (review.expires(), Arc::downgrade(&review));
                let panel = Organizer {
                    catalog, generation: source.row.generation, section: target.section,
                    page: review.position() / ORGANIZER_PAGE, choosing_project: false, review: Some(review),
                };
                if !panel.owns_selection(view) {
                    view.status = "The workspace changed. Drag the chat again.".into();
                    return None;
                }
                view.navigation.organizer = Some(panel);
                view.status = "Review the move before saving.".into();
                Some(expiry)
            });
            if let Ok(Some((until, weak))) = expiry {
                cx.background_executor().timer(until.saturating_duration_since(Instant::now())).await;
                let _ = view.update_in(cx, |view, _, cx| {
                    let Some(review) = weak.upgrade() else { return };
                    if view.navigation.organizer.as_ref().and_then(|p| p.review.as_ref())
                        .is_some_and(|r| Arc::ptr_eq(r, &review)) {
                        view.dismiss_organizer();
                        view.status = "The move review expired. Drag the chat again.".into();
                        cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }

}
