// Each selection holds only one bounded, verified index snapshot. Changing
// owner, filter or checkout page drops it along with the picker selection.
struct ConflictSelection {
    choice: Arc<SavedWorktreeChoice>,
    path: String,
    mask: u8,
    start: usize,
    fingerprint: String,
    request: Arc<()>,
    state: ConflictRead,
}

struct ConflictPages {
    choice: Arc<SavedWorktreeChoice>,
    request: Arc<()>,
    page: Option<musebench_platform::ordinary_profile::GitConflictPage>,
}

enum ConflictRead {
    Summary,
    Pending,
    Unavailable,
    Ready(ConflictSnapshot),
}

struct ConflictSnapshot {
    stages: [ConflictStage; 3],
    active: usize,
    page: usize,
    compare: Option<usize>,
    compare_page: usize,
}

impl ConflictSnapshot {
    fn select_comparison(&mut self, target: usize) -> bool {
        if target >= self.stages.len() { return false; }
        self.compare = Some(target);
        self.compare_page = 0;
        true
    }

    fn comparison_page(&mut self, target: usize, page: usize) -> bool {
        if self.compare != Some(target) || self.stages.get(target).is_none_or(|stage| page >= stage.pages()) {
            return false;
        }
        self.compare_page = page;
        true
    }
}

enum ConflictStage {
    Absent,
    NonText(u32),
    Text(u32, Vec<zeroize::Zeroizing<String>>),
}

impl ConflictStage {
    fn from_entry(entry: Option<(u32, Option<String>)>) -> Self {
        match entry {
            None => Self::Absent,
            Some((mode, None)) => Self::NonText(mode),
            Some((mode, Some(text))) => {
                let text = zeroize::Zeroizing::new(text);
                let mut pages = Vec::new();
                let mut start = 0;
                let mut lines = 0;
                for (offset, ch) in text.char_indices() {
                    if offset - start >= 4096 || lines >= 60 {
                        pages.push(zeroize::Zeroizing::new(text[start..offset].to_owned()));
                        start = offset;
                        lines = 0;
                    }
                    lines += usize::from(ch == '\n');
                }
                pages.push(zeroize::Zeroizing::new(text[start..].to_owned()));
                Self::Text(mode, pages)
            }
        }
    }

    fn pages(&self) -> usize {
        match self {
            Self::Text(_, pages) => pages.len(),
            _ => 1,
        }
    }

    fn label(&self) -> String {
        match self {
            Self::Absent => "Absent from index".into(),
            Self::NonText(mode) => format!("Mode {mode:o} · No text preview"),
            Self::Text(mode, pages) if pages[0].is_empty() => format!("Mode {mode:o} · Empty file"),
            Self::Text(mode, _) => format!("Mode {mode:o}"),
        }
    }
}

impl OrdinaryStartupView {
    fn read_conflict_page(
        &mut self,
        choice: Arc<SavedWorktreeChoice>,
        generation: Arc<()>,
        start: usize,
        expected: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || !self.current_checkout_page(&generation)
            || !window.is_window_active()
            || !window.is_visible()
            || !self
                .navigation
                .worktrees
                .iter()
                .any(|row| Arc::ptr_eq(row, &choice))
        {
            return;
        }
        let token = Arc::new(());
        let Some(picker) = self.navigation.worktree_picker.as_mut() else {
            return;
        };
        picker.conflict_selection = None;
        picker.conflict_pages = Some(ConflictPages {
            choice: choice.clone(),
            request: token.clone(),
            page: None,
        });
        let selected = choice.clone();
        let task = cx.background_executor().spawn(async move {
            choice.git_conflict_page(
                start,
                expected.as_deref(),
                Instant::now() + Duration::from_secs(15),
            )
        });
        let git_load = self.git_load.begin();
        cx.spawn_in(window,async move |view,cx| {
            let result=task.await;
            let _=view.update(cx,|view,cx| {
                if !view.git_load.finish(&git_load) { return; }
                if !view.current_checkout_page(&generation)
                    || !view.navigation.worktrees.iter().any(|row|Arc::ptr_eq(row,&selected)) {cx.notify();return;}
                let Some(picker) = view.navigation.worktree_picker.as_mut() else {cx.notify();return;};
                let Some(pages) = picker.conflict_pages.as_mut() else {cx.notify();return;};
                if !Arc::ptr_eq(&pages.choice,&selected) || !Arc::ptr_eq(&pages.request,&token) {cx.notify();return;}
                match result {
                    Ok(page) => pages.page=Some(page),
                    Err(_) => {picker.conflict_pages=None;
                        view.status="Conflict list changed or could not be verified. Refresh and start again.".into();}
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn read_conflict_stages(
        &mut self,
        generation: Arc<()>,
        request: Arc<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy()
            || !self.current_checkout_page(&generation)
            || !window.is_window_active()
            || !window.is_visible()
        {
            return;
        }
        let Some(selection) = self
            .navigation
            .worktree_picker
            .as_mut()
            .and_then(|p| p.conflict_selection.as_mut())
        else {
            return;
        };
        let choice = selection.choice.clone();
        if !Arc::ptr_eq(&request, &selection.request)
            || !choice.selected_checkout()
            || choice.archived()
            || choice.recovery_only()
            || !self
                .navigation
                .worktrees
                .iter()
                .any(|row| Arc::ptr_eq(row, &choice))
        {
            return;
        }
        if !git_compare_path(&selection.path) {
            return;
        }
        let path = selection.path.clone();
        let mask = selection.mask;
        let start = selection.start;
        let fingerprint = selection.fingerprint.clone();
        let token = Arc::new(());
        selection.request = token.clone();
        selection.state = ConflictRead::Pending;
        let expected = choice.clone();
        let task = cx.background_executor().spawn(async move {
            choice
                .inspect_git_conflict_page(
                    &path,
                    mask,
                    start,
                    &fingerprint,
                    Instant::now() + Duration::from_secs(15),
                )
                .map(|stages| stages.map(ConflictStage::from_entry))
        });
        let git_load = self.git_load.begin();
        cx.spawn_in(window, async move |view, cx| {
            let result = task.await;
            let _ = view.update(cx, |view, cx| {
                if !view.git_load.finish(&git_load) { return; }
                cx.notify();
                let current = view.current_checkout_page(&generation)
                    && view
                        .navigation
                        .worktrees
                        .iter()
                        .any(|row| Arc::ptr_eq(&expected, row));
                let Some(selection) = view
                    .navigation
                    .worktree_picker
                    .as_mut()
                    .and_then(|p| p.conflict_selection.as_mut())
                else {
                    return;
                };
                if !Arc::ptr_eq(&selection.request, &token)
                    || !Arc::ptr_eq(&expected, &selection.choice)
                {
                    return;
                }
                selection.request = Arc::new(());
                selection.state = match result {
                    Ok(stages) if current => {
                        let active = [1, 2, 0]
                            .into_iter()
                            .find(|i| matches!(stages[*i], ConflictStage::Text(..)))
                            .unwrap_or(0);
                        ConflictRead::Ready(ConflictSnapshot {
                            stages,
                            active,
                            page: 0,
                            compare: None,
                            compare_page: 0,
                        })
                    }
                    _ => ConflictRead::Unavailable,
                };
            });
        })
        .detach();
        cx.notify();
    }

    fn conflict_details(
        &self,
        mut area: Div,
        selection: &ConflictSelection,
        picker: &WorktreePicker,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let choice = &selection.choice;
        if !choice.selected_checkout() || choice.archived() || choice.recovery_only() {
            return area.child("Select an active checkout to review conflict contents.");
        }
        let generation = picker.generation.clone();
        let request = selection.request.clone();
        area = area.child(
            Button::new("ordinary.saved.worktrees.conflict.read")
                .label(if matches!(selection.state, ConflictRead::Ready(_)) {
                    "Refresh index stages"
                } else {
                    "Read index stages"
                })
                .on_activate(
                    disabled || matches!(selection.state, ConflictRead::Pending),
                    cx.listener(move |view, _, w, cx| {
                        view.read_conflict_stages(generation.clone(), request.clone(), w, cx);
                    }),
                ),
        );
        let snapshot=match &selection.state {
            ConflictRead::Summary=>return area.child("Read the current Git index without changing files. Use your Git tools to resolve conflicts."),
            ConflictRead::Pending=>return area.child("Reading index stages…"),
            ConflictRead::Unavailable=>return area.child("Unable to verify this conflict. Refresh checkout branches. Protected, oversized or unsupported files may be unavailable."),
            ConflictRead::Ready(snapshot)=>snapshot,
        };
        const LABELS: [&str; 3] = ["Base", "Ours", "Theirs"];
        let stage = &snapshot.stages[snapshot.active];
        area=area.child("Read-only index snapshot. Refresh after external changes. During a rebase, Ours and Theirs refer to Git’s stage order.");
        for (id, label, target, page, blocked) in [
            ("base", "Base · 1", 0, 0, snapshot.active == 0),
            ("ours", "Ours · 2", 1, 0, snapshot.active == 1),
            ("theirs", "Theirs · 3", 2, 0, snapshot.active == 2),
            (
                "prev",
                "Previous page",
                snapshot.active,
                snapshot.page.saturating_sub(1),
                snapshot.page == 0,
            ),
            (
                "next",
                "Next page",
                snapshot.active,
                snapshot.page + 1,
                snapshot.page + 1 >= stage.pages(),
            ),
        ] {
            let generation = picker.generation.clone();
            let request = selection.request.clone();
            let expected = selection.choice.clone();
            area = area.child(
                Button::new(format!("ordinary.saved.worktrees.conflict.{id}"))
                    .label(label)
                    .on_activate(
                        disabled || blocked,
                        cx.listener(move |view, _, window, cx| {
                            if !window.is_window_active()
                                || !window.is_visible()
                                || view.busy()
                                || !view.current_checkout_page(&generation)
                                || !view
                                    .navigation
                                    .worktrees
                                    .iter()
                                    .any(|row| Arc::ptr_eq(&expected, row))
                            {
                                return;
                            }
                            let Some(selection) = view
                                .navigation
                                .worktree_picker
                                .as_mut()
                                .and_then(|p| p.conflict_selection.as_mut())
                            else {
                                return;
                            };
                            if !Arc::ptr_eq(&request, &selection.request)
                                || !Arc::ptr_eq(&expected, &selection.choice)
                            {
                                return;
                            }
                            let ConflictRead::Ready(snapshot) = &mut selection.state else {
                                return;
                            };
                            if page >= snapshot.stages[target].pages() {
                                return;
                            }
                            selection.request = Arc::new(());
                            snapshot.active = target;
                            snapshot.page = page;
                            cx.notify();
                        }),
                    ),
            );
        }
        area = area.child(format!(
            "{} · {} · Page {} of {}",
            LABELS[snapshot.active],
            stage.label(),
            snapshot.page + 1,
            stage.pages()
        ));
        if let ConflictStage::Text(_, pages) = stage {
            area = area.child(pages[snapshot.page].as_str().to_owned());
        }
        area = area.child("Compare against another stage:");
        for (target, label) in [(0, "Compare Base"), (1, "Compare Ours"), (2, "Compare Theirs")] {
            let generation = picker.generation.clone();
            let request = selection.request.clone();
            let expected = selection.choice.clone();
            area = area.child(Button::new(format!("ordinary.saved.worktrees.conflict.compare.{target}"))
                .label(label).on_activate(disabled || snapshot.compare == Some(target), cx.listener(move |view, _, window, cx| {
                    if !window.is_window_active() || !window.is_visible() || view.busy()
                        || !view.current_checkout_page(&generation)
                        || !view.navigation.worktrees.iter().any(|row| Arc::ptr_eq(&expected, row)) { return; }
                    let Some(selection) = view.navigation.worktree_picker.as_mut().and_then(|p| p.conflict_selection.as_mut()) else { return; };
                    if !Arc::ptr_eq(&request, &selection.request) || !Arc::ptr_eq(&expected, &selection.choice) { return; }
                    let ConflictRead::Ready(snapshot) = &mut selection.state else { return; };
                    if !snapshot.select_comparison(target) { return; }
                    selection.request = Arc::new(());
                    cx.notify();
                })));
        }
        if let Some(target) = snapshot.compare {
            let compared = &snapshot.stages[target];
            area = area.child(format!("Comparison: {} · {} · Page {} of {}", LABELS[target], compared.label(), snapshot.compare_page + 1, compared.pages()));
            if let ConflictStage::Text(_, pages) = compared {
                area = area.child(pages[snapshot.compare_page].as_str().to_owned());
            }
            for (id, label, page, blocked) in [
                ("previous", "Previous comparison page", snapshot.compare_page.saturating_sub(1), snapshot.compare_page == 0),
                ("next", "Next comparison page", snapshot.compare_page + 1, snapshot.compare_page + 1 >= compared.pages()),
            ] {
                let generation = picker.generation.clone();
                let request = selection.request.clone();
                let expected = selection.choice.clone();
                area = area.child(Button::new(format!("ordinary.saved.worktrees.conflict.compare.{id}"))
                    .label(label).on_activate(disabled || blocked, cx.listener(move |view, _, window, cx| {
                        if !window.is_window_active() || !window.is_visible() || view.busy()
                            || !view.current_checkout_page(&generation)
                            || !view.navigation.worktrees.iter().any(|row| Arc::ptr_eq(&expected, row)) { return; }
                        let Some(selection) = view.navigation.worktree_picker.as_mut().and_then(|p| p.conflict_selection.as_mut()) else { return; };
                        if !Arc::ptr_eq(&request, &selection.request) || !Arc::ptr_eq(&expected, &selection.choice) { return; }
                        let ConflictRead::Ready(snapshot) = &mut selection.state else { return; };
                        if !snapshot.comparison_page(target, page) { return; }
                        selection.request = Arc::new(());
                        cx.notify();
                    })));
            }
        }
        area
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_conflict_pages_preserve_unicode_and_distinguish_unavailable_sides() {
    let raw = format!("{}🍂{}", "a".repeat(4095), "line\n".repeat(190));
    let ConflictStage::Text(_, pages) =
        ConflictStage::from_entry(Some((0o100644, Some(raw.clone()))))
    else {
        panic!()
    };
    assert!(pages.len() >= 4);
    assert_eq!(pages.iter().map(|p| p.as_str()).collect::<String>(), raw);
    assert!(
        pages
            .iter()
            .all(|p| p.len() <= 4099 && p.lines().count() <= 60)
    );
    assert_ne!(
        ConflictStage::from_entry(None).label(),
        ConflictStage::from_entry(Some((0o100644, None))).label()
    );
    assert!(
        ConflictStage::from_entry(Some((0o100644, Some(String::new()))))
            .label()
            .contains("Empty file")
    );
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_conflict_comparison_pages_are_independent_and_bounded() {
    let text = "x".repeat(9000);
    let mut snapshot = ConflictSnapshot {
        stages: [ConflictStage::from_entry(Some((0o100644, Some(text)))), ConflictStage::Absent,
                 ConflictStage::from_entry(Some((0o100644, None)))],
        active: 0, page: 1, compare: None, compare_page: 0,
    };
    assert!(snapshot.select_comparison(0));
    assert!(snapshot.comparison_page(0, 2));
    assert_eq!(snapshot.page, 1);
    assert!(!snapshot.comparison_page(0, 3));
    assert!(snapshot.select_comparison(1));
    assert_eq!(snapshot.compare_page, 0);
    assert!(!snapshot.comparison_page(0, 1));
    assert!(!snapshot.comparison_page(1, 1));
    assert_ne!(snapshot.stages[1].label(), snapshot.stages[2].label());
    assert!(!snapshot.select_comparison(3));
}
