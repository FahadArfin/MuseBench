use musebench_platform::ordinary_profile::TaskRootChanges;
const ROOT_LIMIT: usize = 6;
const ROOT_PAGE: usize = 10;

#[derive(Clone)]
struct RootRow {
    snapshot: Arc<TaskRootChanges>,
    always_show: bool,
    unavailable: bool,
    page: usize,
}

#[derive(Default)]
struct TaskRoots {
    owner: Option<Selection>,
    open: bool,
    show_quiet: bool,
    rows: Vec<RootRow>,
    message: String,
    revision: Option<String>,
    displayed: Arc<()>,
    missing: usize,
}

enum RootAction {
    Load,
    Scan,
    Pin(String),
    Unpin(String),
    ForgetUnavailable,
    Clear,
}

impl OrdinaryStartupView {
    fn update_visible_roots(&mut self, displayed: &Arc<()>, action: RootAction, w: &mut Window, cx: &mut Context<Self>) {
        let state = &self.navigation.task_roots;
        if state.open && state.owner == self.selected && Arc::ptr_eq(&state.displayed, displayed) {
            self.update_task_roots(action,w,cx);
        }
    }

    fn update_task_roots(&mut self, action: RootAction, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.navigation.unknown { return; }
        let Some(owner) = self.selected.clone().filter(|s| self.saved.sidebar.active.as_ref() == Some(s)) else {return};
        let Some(task) = owner.task_id.clone() else {return};
        let state = &mut self.navigation.task_roots;
        if state.owner.as_ref() != Some(&owner) {
            if !matches!(&action,RootAction::Load) {return;}
            *state = TaskRoots { owner: Some(owner.clone()), ..Default::default() };
        }
        if let RootAction::Pin(id) = &action {
            if !self.saved.sidebar.projects.iter().any(|p| p.id==*id) {return;}
        }
        let scan = matches!(&action,RootAction::Scan);
        if (!state.open || state.revision.is_none()) && !matches!(&action,RootAction::Load) {return;}
        state.open=true;
        state.displayed=Arc::new(());
        let generation=state.displayed.clone();
        state.message=if scan {"Checking registered project folders..."} else {"Verifying project pins..."}.into();
        let previous = state.rows.clone();
        let expected = state.revision.clone();
        if scan {
            for row in &mut state.rows { row.unavailable = true; }
        }
        let profile=self.saved.profile.clone();
        let expected_profile=profile.clone();
        let project=owner.project_id.clone();
        self.loading=true;
        let job=cx.background_executor().spawn(async move {
            let until=Instant::now()+READ_BUDGET;
            let pins=match action {
                RootAction::Load | RootAction::Scan =>
                    TaskRootChanges::read_pins(profile.clone(), &project, &task, until),
                RootAction::ForgetUnavailable => {
                    let verified = previous.iter().map(|r| r.snapshot.project.clone()).collect::<Vec<_>>();
                    TaskRootChanges::forget_unavailable(profile.clone(), &project, &task, expected.as_deref()?, &verified, until)
                }
                other => {
                    let token=expected.as_deref()?;
                    let (id,pin)=match &other {
                        RootAction::Pin(id)=>(Some(id.as_str()),true),
                        RootAction::Unpin(id)=>(Some(id.as_str()),false),
                        RootAction::Clear=>(None,false),
                        _=>return None,
                    };
                    TaskRootChanges::set_pin(profile.clone(), &project, &task, token, id, pin, until)
                }
            };
            let (folders,revision,missing)=pins.ok()?;
            // Never scan a new pin installed by a different window.
            if scan && expected.as_deref()!=Some(revision.as_str()) {return None;}
            let mut rows=Vec::new();
            for folder in folders {
                let prior=previous.iter().find(|r|r.snapshot.same_folder(&folder));
                let mut row=prior.cloned().unwrap_or_else(|| RootRow{
                    snapshot:Arc::new(folder), always_show:true, unavailable:false, page:0
                });
                if scan && prior.is_some() {
                    match TaskRootChanges::inspect(profile.clone(),&project,&task,&row.snapshot.project,
                        Some(row.snapshot.as_ref()),Instant::now()+READ_BUDGET) {
                        Ok(next)=>{
                            row.snapshot=Arc::new(next);
                            row.unavailable=false;
                            row.page=0;
                        }
                        Err(_)=>row.unavailable=true,
                    }
                }
                rows.push(row);
            }
            Some((rows,revision,missing))
        });
        cx.spawn_in(w,async move |this,cx|{
            let result=job.await;
            let _=this.update(cx,|this,cx|{
                this.loading=false;
                let state=&mut this.navigation.task_roots;
                if !Arc::ptr_eq(&generation,&state.displayed) {return;}
                state.displayed=Arc::new(());
                if !Arc::ptr_eq(&expected_profile, &this.saved.profile)
                    || state.owner.as_ref()!=Some(&owner) || this.selected.as_ref()!=Some(&owner)
                    || this.saved.sidebar.active.as_ref()!=Some(&owner) {
                    *state=Default::default();
                } else if let Some((rows,revision,missing))=result {
                    state.rows=rows;
                    state.revision=Some(revision);
                    state.missing=missing;
                    state.message.clear();
                } else {
                    state.revision=None;
                    // Keep the session baselines for matching folder identities;
                    // they are not shown or used until pins are revalidated.
                    for row in &mut state.rows { row.unavailable = true; }
                    state.missing=0;
                    state.message="Could not confirm the folder list. Reload pins from an idle saved chat to retry. Previous comparisons are hidden until verified.".into();
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    fn task_root_controls(&self, disabled: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_2();
        let Some(owner) = self
            .selected
            .as_ref()
            .filter(|o| o.task_id.is_some() && Some(*o) == self.saved.sidebar.active.as_ref())
        else {
            return panel;
        };
        let state = &self.navigation.task_roots;
        if !state.open || state.owner.as_ref() != Some(owner) {
            return panel.child(
                Button::new("ordinary.roots.show")
                    .label("Project changes across folders")
                    .on_activate(
                        disabled,
                        cx.listener(|v, _, w, cx| v.update_task_roots(RootAction::Load, w, cx)),
                    ),
            );
        }
        let scan_scope=state.displayed.clone();
        let clear_scope=state.displayed.clone();
        let hide_scope=state.displayed.clone();
        panel=panel.child("Project folders for this chat")
            .child("Pins stay with this chat on this device. Refresh to compare files. The chat project uses its saved baseline. Each pinned folder starts from its first scan in this session. Unpinning leaves files untouched.")
            .child(div().flex().flex_wrap().gap_1()
                .child(Button::new("ordinary.roots.refresh").label("Refresh all folders")
                    .on_activate(disabled || state.revision.is_none(),cx.listener(move |v,_,w,cx|v.update_visible_roots(&scan_scope,RootAction::Scan,w,cx))))
                .child(Button::new("ordinary.roots.reload").label("Reload pins")
                    .on_activate(disabled,cx.listener(|v,_,w,cx|v.update_task_roots(RootAction::Load,w,cx))))
                .child(Button::new("ordinary.roots.hide").label("Hide folders")
                    .on_activate(disabled,cx.listener(move |v,_,_,cx|{
                        let state=&mut v.navigation.task_roots;
                        if state.open && state.owner == v.selected && Arc::ptr_eq(&state.displayed,&hide_scope) {
                            state.open=false;cx.notify();
                        }
                    })))
                .child(Button::new("ordinary.roots.clear").label("Unpin all folders")
                    .on_activate(disabled || state.revision.is_none() || (state.rows.len()<=1 && state.missing==0),
                        cx.listener(move |v,_,w,cx|v.update_visible_roots(&clear_scope,RootAction::Clear,w,cx)))));
        if state.missing>0 {
            panel=panel.child(format!("{} unavailable pins excluded from scans. Reload pins to check again.",state.missing));
            if state.rows.len()>1 {
                let scope=state.displayed.clone();
                panel=panel.child(Button::new("ordinary.roots.unavailable.remove")
                    .label("Unpin unavailable folders only")
                    .on_activate(disabled || state.revision.is_none(),cx.listener(move |v,_,w,cx|{
                        v.update_visible_roots(&scope,RootAction::ForgetUnavailable,w,cx)
                    })));
            }
        }
        if !state.message.is_empty() {
            panel = panel.child(div().id("ordinary.roots.status").role(Role::Status).child(state.message.clone()));
        }
        let quiet =
            |row: &RootRow| row.snapshot.scanned() && !row.unavailable && !row.always_show && row.snapshot.changes.is_empty();
        let count = state.rows.iter().filter(|r| quiet(r)).count();
        if count > 0 {
            let scope = state.displayed.clone();
            panel = panel.child(
                Button::new("ordinary.roots.quiet")
                    .label(format!(
                        "{} unchanged pinned folders ({count})",
                        if state.show_quiet { "Hide" } else { "Show" }
                    ))
                    .on_activate(
                        disabled,
                        cx.listener(move |v, _, _, cx| {
                            let state = &mut v.navigation.task_roots;
                            if !state.open || state.owner != v.selected || !Arc::ptr_eq(&state.displayed, &scope) { return; }
                            state.show_quiet = !state.show_quiet;
                            cx.notify();
                        }),
                    ),
            );
        }
        let mut ordered: Vec<_> = state.rows.iter().enumerate().collect();
        ordered.sort_by_key(|(_, row)| !row.always_show);
        for (i, row) in ordered {
            if quiet(row) && !state.show_quiet {
                continue;
            }
            let root = &row.snapshot;
            let active = root.project == owner.project_id;
            let kind = if active {
                "Chat project"
            } else if row.always_show {
                "Pinned"
            } else {
                "Pinned · Changes only"
            };
            let mut group = div()
                .flex()
                .flex_col()
                .gap_1()
                .child(format!("{kind} · {}", root.name))
                .child(root.path.clone());
            if row.unavailable {
                group = group.child(if self.workspace_read_pending() {
                    "Checking files..."
                } else {
                    "Unavailable. The last comparison is hidden. Refresh to retry."
                });
            } else if !root.scanned() {
                group = group.child("Not scanned. Refresh all folders to compare.");
            } else {
                let n = root.changes.len();
                group = group.child(format!(
                    "At last scan · {n} changed {} since {}",
                    if n == 1 { "file" } else { "files" },
                    if active {
                        "the chat baseline"
                    } else {
                        "the first scan"
                    }
                ));
                for (path, status) in root
                    .changes
                    .iter()
                    .skip(row.page * ROOT_PAGE)
                    .take(ROOT_PAGE)
                {
                    group = group.child(format!("{status} · {path}"));
                }
                if n > ROOT_PAGE {
                    group = group.child(format!(
                        "Page {} of {}",
                        row.page + 1,
                        n.div_ceil(ROOT_PAGE)
                    ));
                    for (label, page) in [
                        ("Previous paths", row.page.saturating_sub(1)),
                        ("Next paths", row.page + 1),
                    ] {
                        let scope = state.displayed.clone();
                        group = group.child(
                            Button::new(format!("ordinary.roots.{i}.{label}"))
                                .label(label)
                                .on_activate(
                                    disabled || page == row.page || page * ROOT_PAGE >= n,
                                    cx.listener(move |v, _, _, cx| {
                                        let state = &mut v.navigation.task_roots;
                                        if !state.open || state.owner != v.selected || !Arc::ptr_eq(&state.displayed, &scope) { return; }
                                        if let Some(r) = state.rows.get_mut(i) {
                                            r.page = page;
                                        }
                                        cx.notify();
                                    }),
                                ),
                        );
                    }
                }
            }
            if !active {
                let remove=root.project.clone();
                let scope=state.displayed.clone();
                let visibility_scope=state.displayed.clone();
                group = group.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .child(
                            Button::new(("ordinary.roots.pin", i))
                                .label(if row.always_show {
                                    "Hide when unchanged"
                                } else {
                                    "Always show"
                                })
                                .on_activate(
                                    disabled,
                                    cx.listener(move |v, _, _, cx| {
                                        let state = &mut v.navigation.task_roots;
                                        if !state.open || state.owner != v.selected || !Arc::ptr_eq(&state.displayed, &visibility_scope) { return; }
                                        if let Some(r) = state.rows.get_mut(i) {
                                            r.always_show = !r.always_show;
                                        }
                                        cx.notify();
                                    }),
                                ),
                        )
                        .child(
                            Button::new(("ordinary.roots.remove", i))
                                .label("Unpin folder")
                                .on_activate(disabled || state.revision.is_none(),cx.listener(move |v,_,w,cx|{
                                    v.update_visible_roots(&scope,RootAction::Unpin(remove.clone()),w,cx)
                                })),
                        ),
                );
            }
            panel = panel.child(group);
        }
        if state.revision.is_some() && !state.rows.is_empty() && state.rows.len() < ROOT_LIMIT && state.missing==0 {
            panel = panel.child("Other projects on this sidebar page");
            for p in &self.saved.sidebar.projects {
                if state.rows.iter().any(|r| r.snapshot.project == p.id) {
                    continue;
                }
                let id = p.id.clone();
                let scope=state.displayed.clone();
                panel = panel.child(
                    Button::new(format!("ordinary.roots.add.{id}"))
                        .label(format!("Pin {}", p.name))
                        .on_activate(
                            disabled,
                            cx.listener(move |v, _, w, cx| {
                                v.update_visible_roots(&scope,RootAction::Pin(id.clone()), w, cx)
                            }),
                        ),
                );
            }
        }
        panel
    }
}
