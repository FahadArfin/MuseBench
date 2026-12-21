use musebench_platform::ordinary_profile::{SavedSidebar, SavedSidebarMove, SidebarSection};

const ORGANIZER_PAGE: usize = 10;

#[derive(Clone)]
struct Organizer {
    catalog: Arc<SavedSidebar>,
    generation: String,
    section: SidebarSection,
    choosing_project: bool,
    page: usize,
    review: Option<Arc<SavedSidebarMove>>,
}
impl Organizer {
    fn owns_selection(&self, view: &OrdinaryStartupView) -> bool {
        view.section == Section::Code
            && view.saved.generation == self.generation
            && self.catalog.owns_workspace(
                &view.saved.profile,
                view.saved.sidebar.active_project_root.as_deref(),
            )
            && view.selected == view.saved.sidebar.active
            && view.selected.as_ref().is_some_and(|s| {
                s.project_id == self.catalog.project()
                    && s.task_id.as_deref() == self.catalog.task()
            })
    }

    // A queued click or background result belongs to exactly the rows and
    // review displayed when the user chose it, including the destination.
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        self.owns_selection(view)
            && !view.busy()
            && !view.closing
            && !view.navigation.unknown
            && !view.schedule_runtime.present()
            && view.navigation_owners().is_empty()
            && view.navigation.organizer.as_ref().is_some_and(|panel| {
                Arc::ptr_eq(&self.catalog, &panel.catalog)
                    && self.section == panel.section
                    && self.choosing_project == panel.choosing_project
                    && self.page == panel.page
                    && match (&self.review, &panel.review) {
                        (None, None) => true,
                        (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                        _ => false,
                    }
            })
    }

    fn jump(&mut self, section: SidebarSection, choosing_project: bool) {
        self.page = self.catalog.position(&section).unwrap_or(0) / ORGANIZER_PAGE;
        self.section = section;
        self.choosing_project = choosing_project;
        self.review = None;
    }
    fn project_name(&self, id: &str) -> String {
        self.catalog
            .rows(&SidebarSection::Projects)
            .find(|r| r.0 == id)
            .map(|r| r.1.to_owned())
            .unwrap_or_else(|| id.into())
    }
    fn section_title(&self) -> String {
        match &self.section {
            SidebarSection::Projects if self.choosing_project => {
                "Choose the destination project".into()
            }
            SidebarSection::Projects => "Projects".into(),
            SidebarSection::Pinned => "Pinned chats".into(),
            SidebarSection::Recents => "Recent chats".into(),
            SidebarSection::Chats(id) => format!("Chats in {}", self.project_name(id)),
        }
    }
    fn moving(&self) -> String {
        if self.section == SidebarSection::Projects && !self.choosing_project {
            return self.project_name(self.catalog.project());
        }
        self.catalog
            .rows(&SidebarSection::Chats(self.catalog.project().into()))
            .find(|r| Some(r.0) == self.catalog.task())
            .map(|r| r.1.to_owned())
            .unwrap_or_default()
    }
}

impl OrdinaryStartupView {
    pub(super) fn organizing(&self) -> bool {
        self.navigation.organizer.is_some()
    }
    pub(super) fn dismiss_organizer(&mut self) {
        self.navigation.organizer = None;
    }

    pub(super) fn organizer_button(
        &self,
        id: &'static str,
        busy: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let label = if self.organizing() { "Close organizer" } else { "Organize sidebar" };
        let button = if id == "ordinary.organize.sidebar" {
            Button::new(id).accessibility_label(label)
                .child(div().flex().items_center().gap_2().w_full()
                    .child(gpui_kit::component::Icon::new(ShellIcon::SlidersHorizontal).size(px(16.)))
                    .child(label))
        } else {
            Button::new(id).label(label)
        };
        button
            .on_activate(
                busy || (!self.organizing()
                    && (self.navigation.unknown || self.saved.sidebar.active.is_none())),
                cx.listener(|this, _, window, cx| {
                    if this.organizing() {
                        this.dismiss_organizer();
                        cx.notify();
                    } else {
                        this.open_organizer(window, cx);
                    }
                }),
            )
    }

    fn open_organizer(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.navigation.unknown {
            return;
        }
        if self.navigation.reviewing_navigation()
            || !self.navigation_owners().is_empty()
            || self.schedule_runtime.present()
        {
            self.status =
                "Finish the active chat, form or scheduled run before organizing the sidebar."
                    .into();
            cx.notify();
            return;
        }
        let Some(selection) = self.saved.sidebar.active.clone() else {
            return;
        };
        if self.selected.as_ref() != Some(&selection) {
            self.status = "Open the saved project before organizing its chats.".into();
            cx.notify();
            return;
        }
        if !self.navigate_local_section(Section::Code, window, cx) {
            return;
        }
        self.loading = true;
        self.status = "Reading the saved sidebar…".into();
        let profile = self.saved.profile.clone();
        let generation = self.saved.generation.clone();
        let selected = selection.clone();
        let read = cx.background_executor().spawn(async move {
            SavedSidebar::read(
                profile,
                &selected.project_id,
                selected.task_id.as_deref(),
                Instant::now() + Duration::from_secs(15),
            )
        });
        cx.spawn_in(window,async move|this,cx|{
            let result=read.await;
            let _=this.update_in(cx,|this,_,cx|{
                this.loading=false;
                if this.selected.as_ref()!=Some(&selection)
                    || this.saved.sidebar.active.as_ref()!=Some(&selection)
                    || this.saved.generation!=generation
                    || this.section!=Section::Code || this.closing {cx.notify();return;}
                match result {
                    Ok(catalog) if catalog.owns_workspace(&this.saved.profile, this.saved.sidebar.active_project_root.as_deref())
                        && !this.navigation.reviewing_navigation() && this.navigation_owners().is_empty()
                        && !this.schedule_runtime.present() => {
                        let section=if catalog.can_move_chat(){SidebarSection::Chats(selection.project_id)}
                            else{SidebarSection::Projects};
                        let page=catalog.position(&section).unwrap_or(0)/ORGANIZER_PAGE;
                        this.navigation.organizer=Some(Organizer{catalog:Arc::new(catalog),generation,section,
                            choosing_project:false,page,review:None});
                        this.status="Choose a position or open another item.".into();
                    },
                    _=>this.status="The saved sidebar is unavailable. Finish pending work and reopen the saved project.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn review_sidebar_position(
        &mut self,
        displayed: &Organizer,
        before: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !displayed.current(self) || displayed.review.is_some() || displayed.choosing_project {
            return;
        }
        let displayed = displayed.clone();
        let section = displayed.section.clone();
        let moving =
            matches!(&section,SidebarSection::Chats(id) if id!=displayed.catalog.project());
        let pending = displayed.catalog.clone();
        self.loading = true;
        self.status = if moving {
            "Reviewing the destination folder and saved prompts…".into()
        } else {
            "Checking the new position…".into()
        };
        let review = cx.background_executor().spawn(async move {
            pending.review_with_reason(
                section,
                before.as_deref(),
                Instant::now() + Duration::from_secs(60),
            )
        });
        cx.spawn_in(window,async move|this,cx|{
            let result=review.await;
            let mut expiry=None;
            let _=this.update_in(cx,|this,_,cx|{
                this.loading=false;
                cx.notify();
                if !displayed.current(this) { return; }
                let Some(panel)=this.navigation.organizer.as_mut() else{return;};
                match result{
                    Ok(review)=>{
                        let approved=Arc::new(review);
                        expiry=Some((approved.expires(),Arc::downgrade(&approved)));
                        panel.review=Some(approved);
                        this.status="Review the move before saving.".into();
                    }
                    Err((ColdComposerError::Stale, _))=>{
                        this.dismiss_organizer();
                        this.status="The workspace changed. Open Organize sidebar again to load the new order.".into();
                    }
                    Err((ColdComposerError::Unsupported, Some(reason))) if moving=>{
                        this.status=format!("This chat cannot move to another project. {reason}");
                    }
                    Err(_) if moving=>this.status="This chat cannot move to that folder. Check the destination, saved session, queue, attachments, linked chats and checkpoints.".into(),
                    Err(_)=>this.status="The new position could not be verified. Check that the project folder is available.".into(),
                }
            });
            drop(displayed);
            if let Some((until,weak))=expiry {
                cx.background_executor().timer(until.saturating_duration_since(Instant::now())).await;
                let _=this.update_in(cx,|this,_,cx|{
                    let Some(review)=weak.upgrade() else{return;};
                    if let Some(p)=this.navigation.organizer.as_mut()
                        .filter(|p|p.review.as_ref().is_some_and(|r|Arc::ptr_eq(r,&review))) {
                        p.review=None;
                        this.status="The move review expired. Choose a position again.".into();
                        cx.notify();
                    }
                });
            }
        }).detach();
        cx.notify();
    }

    fn organizer_position_button(
        &self,
        id: String,
        label: &'static str,
        before: Option<String>,
        blocked: bool,
        cx: &mut Context<Self>,
    ) -> Button {
        let displayed = self
            .navigation
            .organizer
            .as_ref()
            .expect("open sidebar organizer")
            .clone();
        Button::new(SharedString::from(id))
            .label(label)
            .on_activate(
                blocked,
                cx.listener(move |this, _, window, cx| {
                    this.review_sidebar_position(&displayed, before.clone(), window, cx)
                }),
            )
    }

    pub(super) fn render_organizer(&self, busy: bool, cx: &mut Context<Self>) -> AnyElement {
        let panel = self
            .navigation
            .organizer
            .as_ref()
            .expect("open sidebar organizer");
        let catalog = &panel.catalog;
        let disabled = busy || !panel.current(self);
        let mut body = div()
            .id("ordinary.organize.panel")
            .min_h_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap_3()
            .role(Role::Group)
            .aria_label("Organize sidebar")
            .overflow_y_scroll()
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(div().text_lg().child("Organize sidebar"))
                    .child(
                        Button::new("ordinary.organize.done")
                            .label("Done")
                            .on_activate(
                                busy,
                                cx.listener(|this, _, _, cx| {
                                    this.dismiss_organizer();
                                    this.status = "Sidebar organizer closed.".into();
                                    cx.notify();
                                }),
                            ),
                    ),
            );
        let heading = panel.section_title();
        if let Some(review) = &panel.review {
            let reorder = review.reorder_endpoints();
            let row_name = |index| {
                catalog.rows(review.section()).nth(index).map(|(_, title, owner)| {
                    if *review.section() == SidebarSection::Projects {
                        title.to_owned()
                    } else {
                        format!("{} · {}", panel.project_name(owner), title)
                    }
                })
            };
            let item = if let Some((from, _, _)) = reorder {
                let Some(title) = row_name(from) else { return body.child("Refresh the sidebar.").into_any_element() };
                title
            } else { panel.moving() };
            body = body.child(div().child(format!(
                "Move “{item}” to position {} of {} in {heading}",
                review.position() + 1,
                review.total()
            )));
            if let Some((from, anchor, after)) = reorder {
                let Some(target) = row_name(anchor) else { return body.child("Refresh the sidebar.").into_any_element() };
                let direction = if after { "after" } else { "before" };
                body = body.child(format!("Move from position {} to just {direction} “{target}” (currently {}).",
                    from + 1, anchor + 1))
                    .child("Only this list changes. Project membership and pinned status stay the same.");
            } else if let (Some((path, revision, count)), Some((draft, prompts))) =
                (review.destination(), review.prompt_counts())
            {
                body=body.child(div().child(format!("Destination folder   {path}")))
                    .child(div().child(format!("{count} files in snapshot {}",revision.chars().take(12).collect::<String>())))
                    .child(div().child(format!("{} · {prompts} saved {}", if draft { "Draft included" } else { "No draft" }, if prompts == 1 { "prompt" } else { "prompts" })))
                    .child(div().child("Project files stay where they are. Change review starts from this snapshot. The current check, acceptance and plan approval are cleared."));
            } else if *review.section() == SidebarSection::Pinned && !catalog.pinned() {
                body = body.child("This also pins the chat and removes it from Recents.");
            } else if *review.section() == SidebarSection::Recents && catalog.pinned() {
                body = body.child("This also unpins the chat.");
            }
            let approved = review.clone();
            let displayed = panel.clone();
            let reviewed = panel.clone();
            return body
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .child(
                            Button::new("ordinary.organize.apply")
                                .label(if review.destination().is_some() {
                                    "Move chat"
                                } else {
                                    "Save position"
                                })
                                .on_activate(
                                    disabled,
                                    cx.listener(move |this, _, w, cx| {
                                        if displayed.current(this)
                                            && Instant::now() < approved.expires()
                                        {
                                            this.navigate_saved(
                                                Action::Organize(approved.clone()),
                                                w,
                                                cx,
                                            );
                                        }
                                    }),
                                ),
                        )
                        .child(
                            Button::new("ordinary.organize.back")
                                .label(if reorder.is_some() { "Cancel move" } else { "Back" })
                                .on_activate(
                                    disabled,
                                    cx.listener(move |this, _, _, cx| {
                                        if !reviewed.current(this) {
                                            return;
                                        }
                                        if reorder.is_some() {
                                            this.dismiss_organizer();
                                            this.status = "Move cancelled.".into();
                                            cx.notify();
                                            return;
                                        }
                                        if let Some(p) = this.navigation.organizer.as_mut() {
                                            p.review = None;
                                        }
                                        this.status = "Choose a position.".into();
                                        cx.notify();
                                    }),
                                ),
                        ),
                )
                .into_any_element();
        }

        let item = panel.moving();
        let mut tabs = div().flex().flex_wrap().gap_2();
        let choices = [
            ("projects", "Projects", SidebarSection::Projects, false),
            (
                "chats",
                "Project chats",
                SidebarSection::Chats(catalog.project().into()),
                false,
            ),
            ("pins", "Pinned", SidebarSection::Pinned, false),
            ("recent", "Recents", SidebarSection::Recents, false),
            ("move", "Move to project…", SidebarSection::Projects, true),
        ];
        let can_move = catalog.can_move_chat();
        for (id, title, section, choose) in choices {
            let here = panel.section == section && choose == panel.choosing_project;
            let displayed = panel.clone();
            tabs = tabs.child(
                Button::new(SharedString::from(format!("ordinary.organize.show.{id}")))
                    .label(title)
                    .on_activate(
                        disabled || here || choose && !can_move,
                        cx.listener(move |this, _, _, cx| {
                            if !displayed.current(this) {
                                return;
                            }
                            if let Some(p) = this.navigation.organizer.as_mut() {
                                p.jump(section.clone(), choose);
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
        let position = catalog.position(&panel.section);
        let count = catalog.rows(&panel.section).len();
        body = body
            .child(tabs)
            .child(div().child(format!("{heading} ({count})")));
        let reorder =
            !panel.choosing_project && (panel.section == SidebarSection::Projects || can_move);
        if reorder {
            let first = catalog.rows(&panel.section).next().map(|r| r.0.to_owned());
            let mut buttons = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_2()
                .child(div().child(format!("Moving “{item}”")))
                .child(self.organizer_position_button(
                    "ordinary.organize.top".into(),
                    if count == 0 { "Move here" } else { "First" },
                    first,
                    disabled || position == Some(0),
                    cx,
                ));
            if count > 0 {
                if let Some(i) = position {
                    if i > 0 {
                        let up = catalog
                            .rows(&panel.section)
                            .nth(i - 1)
                            .map(|r| r.0.to_owned());
                        buttons = buttons.child(self.organizer_position_button(
                            "ordinary.organize.up".into(),
                            "Up",
                            up,
                            disabled,
                            cx,
                        ));
                    }
                    if i + 1 < count {
                        // Moving below the last other row appends the item.
                        let down = catalog
                            .rows(&panel.section)
                            .nth(i + 2)
                            .map(|r| r.0.to_owned());
                        buttons = buttons.child(self.organizer_position_button(
                            "ordinary.organize.down".into(),
                            "Down",
                            down,
                            disabled,
                            cx,
                        ));
                    }
                }
                buttons = buttons.child(self.organizer_position_button(
                    "ordinary.organize.last".into(),
                    "Last",
                    None,
                    disabled || position == Some(count - 1),
                    cx,
                ));
            }
            body = body.child(buttons);
        } else if !panel.choosing_project {
            body = body.child("Open a chat to move it.");
        }
        let start = panel.page * ORGANIZER_PAGE;
        if count > ORGANIZER_PAGE {
            let mut pager = div().flex().items_center().gap_2();
            for (title, delta, off) in [
                ("Previous", -1isize, start == 0),
                ("Next", 1, start + ORGANIZER_PAGE >= count),
            ] {
                let displayed = panel.clone();
                pager = pager.child(
                    Button::new(SharedString::from(format!(
                        "ordinary.organize.page.{title}"
                    )))
                    .label(title)
                    .on_activate(
                        disabled || off,
                        cx.listener(move |this, _, _, cx| {
                            if !displayed.current(this) {
                                return;
                            }
                            if let Some(p) = this.navigation.organizer.as_mut() {
                                p.page = p.page.saturating_add_signed(delta);
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
            body = body.child(pager.child(format!(
                "{}–{} of {count}",
                start + 1,
                (start + ORGANIZER_PAGE).min(count)
            )));
        }
        for (i, (id, title, owner)) in catalog
            .rows(&panel.section)
            .enumerate()
            .skip(start)
            .take(ORGANIZER_PAGE)
        {
            let active = position == Some(i);
            let suffix = if matches!(
                panel.section,
                SidebarSection::Pinned | SidebarSection::Recents
            ) {
                format!("  ·  {}", panel.project_name(owner))
            } else {
                String::new()
            };
            let mut row = div().flex().flex_wrap().items_center().gap_2().child(
                div().min_w_0().flex_1().child(format!(
                    "{}. {title}{suffix}{}",
                    i + 1,
                    if active { "  (current)" } else { "" }
                )),
            );
            if !active {
                let key = id.to_owned();
                let project = owner.to_owned();
                let choose = panel.choosing_project;
                let project_row = panel.section == SidebarSection::Projects;
                let displayed = panel.clone();
                row = row.child(
                    Button::new(SharedString::from(format!("ordinary.organize.open.{i}")))
                        .label(if choose { "Choose" } else { "Open" })
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, w, cx| {
                                if !displayed.current(this) {
                                    return;
                                }
                                if choose {
                                    if let Some(p) = this.navigation.organizer.as_mut() {
                                        p.jump(SidebarSection::Chats(key.clone()), false);
                                    }
                                    cx.notify();
                                } else {
                                    let action = if project_row {
                                        Action::Project(key.clone())
                                    } else {
                                        Action::Task(project.clone(), key.clone())
                                    };
                                    this.navigate_saved(action, w, cx);
                                }
                            }),
                        ),
                );
                if reorder && !position.is_some_and(|v| v + 1 == i) {
                    row = row.child(self.organizer_position_button(
                        format!("ordinary.organize.before.{i}"),
                        "Move before",
                        Some(id.to_owned()),
                        disabled,
                        cx,
                    ));
                }
            }
            body = body.child(row);
        }
        body.into_any_element()
    }
}
