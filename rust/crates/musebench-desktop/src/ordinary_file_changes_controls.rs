#[derive(Clone)]
enum ChangeAction {
    Filter(Filter),
    GroupSearch,
    Directory(String),
    Cursor(usize),
    Open(usize),
    ShowContext(usize),
    ToggleWhitespace(usize),
    Hunk(usize, usize),
    Jump(usize, View, usize),
    Versions(usize),
    AllFiles,
    OpenVersion(usize, usize),
    Review(usize),
    Copy(usize, Option<String>),
    GuideStart,
    GuideResume,
    GuideNoted,
    GuideObsolete,
    GuideObsoletePage(usize),
    GuideObsoleteCopy(Arc<ParkedNote>),
    GuideNext(usize),
    GuideCheck(usize),
    GuideCopy,
    GuideCopyPage(usize),
    GuideCopyConfirm(Arc<NotesCopySnapshot>),
    GuideCopyCancel,
    ProtectedNotesOpen,
    ProtectedNotesClose,
    ProtectedNotesPage(usize),
    ProtectedNotesReviewSave,
    ProtectedNotesSave(Arc<CurrentGuidedNotes>),
    ProtectedNotesCopy(Arc<StoredGuidedNotes>),
    ProtectedNotesReviewClear,
    ProtectedNotesClear(Arc<StoredGuidedNotes>),
    ProtectedNotesCancel,
    CopyChecklist,
    Reset,
}

impl OrdinaryStartupView {
    fn current_changes_mut(&mut self, key: ChangeKey) -> Option<&mut ChangeBrowser> {
        if self.closing || self.section != Section::Code || self.selected != self.saved.sidebar.active {
            return None;
        }
        let browser = if key.capture {
            self.reports.browser.as_mut()?
        } else {
            &mut self.navigation.refreshed_files.as_mut()?.browser
        };
        (browser.key == key && self.selected.as_ref() == Some(&browser.owner)).then_some(browser)
    }

    fn change_action(&mut self, key: ChangeKey, action: ChangeAction, w: &mut Window, cx: &mut Context<Self>) {
        if self.chat_selection_busy() || (!key.capture && self.busy()) { return; }
        let Some(b) = self.current_changes_mut(key) else { return };
        if b.query.update(cx, |q, cx| q.marked_text_range(w, cx).is_some()) { return; }
        if b.guide.as_ref().is_some_and(|guide| guide.composing(w, cx)) { return; }
        match action {
            ChangeAction::GuideStart | ChangeAction::GuideResume if !key.capture => {
                self.open_guide_step(key, matches!(action, ChangeAction::GuideStart), w, cx);
            }
            ChangeAction::GuideObsolete if !key.capture => {
                b.recovered.show_obsolete = !b.recovered.show_obsolete;
                b.version = b.version.wrapping_add(1);
            }
            ChangeAction::GuideObsoletePage(i) if !key.capture && b.recovered.show_obsolete
                && i < b.recovered.obsolete.len() => {
                b.recovered.page = i;
                b.version = b.version.wrapping_add(1);
            }
            ChangeAction::GuideObsoleteCopy(expected) if !key.capture && b.recovered.show_obsolete
                && w.is_visible() && w.is_window_active() => {
                let Some(note) = b.recovered.obsolete.get(b.recovered.page) else { return };
                if !Arc::ptr_eq(note, &expected) || note.owner != b.owner { return; }
                let path = note.path.replace(['\r', '\n'], " ");
                let text = format!("Obsolete local comment\nSource revision {}\nFile {}\n\n{}",
                    note.revision, path, note.text);
                if text.len() > 1_048_576 {
                    self.status = "This obsolete comment exceeds the clipboard limit.".into();
                    cx.notify();
                    return;
                }
                self.status = if super::feedback::copy_report(text, cx) {
                    "Obsolete comment copied with its original source revision."
                } else { "Clipboard unavailable. Try copying again." }.into();
            }
            ChangeAction::GuideNoted if !key.capture => {
                let Some(i) = b.next_noted_file(cx) else { return };
                b.choose(i);
                self.read_file_comparison(i, View::Changes, 0, w, cx);
            }
            ChangeAction::GuideNext(i) if !key.capture && b.is_selected(i) => {
                self.verify_guide_mark(key, i, GuideMark::Advance, w, cx);
            }
            ChangeAction::GuideCheck(i) if !key.capture && b.is_selected(i) => {
                self.verify_guide_mark(key, i, GuideMark::Check, w, cx);
            }
            ChangeAction::GuideCopy if !key.capture && w.is_visible() && w.is_window_active() => {
                if !b.open_notes_copy(cx) {
                    self.status = "The selected review could not be prepared within the clipboard limit. Copy individual obsolete comments before closing.".into();
                }
            }
            ChangeAction::GuideCopyPage(page) if !key.capture => {
                if let Some(review) = b.notes_copy.as_mut().filter(|r| page < r.snapshot.pages.len()) {
                    review.page = page;
                    b.version = b.version.wrapping_add(1);
                }
            }
            ChangeAction::GuideCopyCancel if !key.capture => {
                b.notes_copy = None;
                b.version = b.version.wrapping_add(1);
            }
            ChangeAction::GuideCopyConfirm(expected) if !key.capture && w.is_visible() && w.is_window_active() => {
                if b.notes_copy.as_ref().is_none_or(|r| !Arc::ptr_eq(&r.snapshot, &expected)) || b.owner != expected.owner { return; }
                let exact = b.notes_copy_text(cx).is_some_and(|(text, current, obsolete)|
                    text == expected.text && current == expected.current && obsolete == expected.obsolete);
                b.notes_copy = None;
                b.version = b.version.wrapping_add(1);
                self.status = if !exact {
                    "The notes or their reviewed scope changed. Open the notes review again."
                } else if super::feedback::copy_report(expected.text.clone(), cx) {
                    "Private review notes copied with their original revisions."
                } else {
                    "Clipboard unavailable. Open the notes review again before retrying."
                }.into();
            }
            ChangeAction::ProtectedNotesOpen if !key.capture && w.is_visible() && w.is_window_active() => {
                self.load_protected_notes(key, w, cx);
                return;
            }
            ChangeAction::ProtectedNotesClose if !key.capture => {
                b.protected_notes = None;
                b.version = b.version.wrapping_add(1);
            }
            ChangeAction::ProtectedNotesPage(page) if !key.capture => {
                if let Some(review) = &mut b.protected_notes {
                    let text = review.candidate.as_ref().map(|row| row.text.as_str())
                        .or_else(|| review.stored.as_ref().map(|row| row.text.as_str()));
                    if text.is_some_and(|text| page < note_pages(text).len()) {
                        review.page = page;
                        b.version = b.version.wrapping_add(1);
                    }
                }
            }
            ChangeAction::ProtectedNotesReviewSave if !key.capture && w.is_visible() && w.is_window_active() => {
                self.prepare_protected_notes_save(key, cx);
            }
            ChangeAction::ProtectedNotesSave(candidate) if !key.capture && w.is_visible() && w.is_window_active() => {
                self.save_protected_notes(key, candidate, w, cx);
                return;
            }
            ChangeAction::ProtectedNotesCopy(stored) if !key.capture && w.is_visible() && w.is_window_active() => {
                if b.protected_notes.as_ref().is_none_or(|r| r.candidate.is_some() || r.deleting
                    || r.stored.as_ref().is_none_or(|held| !Arc::ptr_eq(held, &stored))) { return; }
                self.status = if super::feedback::copy_report(stored.text.clone(), cx) {
                    "Saved historical notes copied."
                } else { "Clipboard unavailable. Try copying again." }.into();
            }
            ChangeAction::ProtectedNotesReviewClear if !key.capture && w.is_visible() && w.is_window_active() => {
                if let Some(review) = b.protected_notes.as_mut().filter(|r| r.candidate.is_none() && r.stored.is_some()) {
                    review.deleting = true;
                    b.version = b.version.wrapping_add(1);
                }
            }
            ChangeAction::ProtectedNotesClear(stored) if !key.capture && w.is_visible() && w.is_window_active() => {
                self.clear_protected_notes(key, stored, w, cx);
                return;
            }
            ChangeAction::ProtectedNotesCancel if !key.capture => {
                if let Some(review) = &mut b.protected_notes {
                    review.candidate = None;
                    review.deleting = false;
                    review.page = 0;
                    b.version = b.version.wrapping_add(1);
                }
            }
            ChangeAction::AllFiles if !key.capture => {
                if b.indexed_all {
                    b.all_files = !b.all_files;
                    b.filter = Filter::All;
                    b.directory.clear();
                    b.rebuild(false);
                } else {
                    self.load_all_review_files(key, w, cx);
                }
            }
            ChangeAction::Filter(filter) => {
                b.filter = filter;
                b.directory.clear();
                b.rebuild(false);
            }
            ChangeAction::GroupSearch if !b.search.is_empty() => {
                b.grouped_search = !b.grouped_search;
                b.directory.clear();
                b.rebuild(false);
                b.query.read(cx).focus_handle(cx).focus(w, cx);
            }
            ChangeAction::Directory(path) if b.showing_folders() => {
                let old = std::mem::replace(&mut b.directory, path);
                b.rebuild(false);
                if let Some(cursor) = return_folder_index(&old, &b.directory, &b.visible) {
                    b.cursor = cursor;
                }
                b.query.read(cx).focus_handle(cx).focus(w, cx);
            }
            ChangeAction::Cursor(pos) => {
                b.cursor = pos.min(b.visible.len().saturating_sub(1));
                b.query.read(cx).focus_handle(cx).focus(w, cx);
            }
            ChangeAction::Hunk(i, target) if b.is_selected(i) && b.diff_rows.is_some() => {
                if let Some(page) = b.hunks.jump(target) {
                    if let Some((run, revision)) = &b.capture {
                        let request = version_request(run, revision, &b.index.files[i].path, View::Changes, page);
                        self.read_saved_report(request, w, cx);
                    } else {
                        self.read_file_comparison(i, View::Changes, page, w, cx);
                    }
                }
            }
            ChangeAction::ToggleWhitespace(i) if b.is_selected(i) && b.diff_rows.is_some() => {
                b.show_whitespace = !b.show_whitespace;
                b.version = b.version.wrapping_add(1);
            }
            ChangeAction::Open(i) | ChangeAction::ShowContext(i) => {
                if matches!(action, ChangeAction::ShowContext(_)) {
                    if !b.is_selected(i) || b.diff_rows.is_none() { return; }
                    b.full_context = !b.full_context;
                } else {
                    if !b.matched.contains(&i) { return; }
                    b.prepare_guide_note(i, w, cx);
                    b.choose(i);
                }
                if let Some((run, revision)) = &b.capture {
                    let request = version_request(run, revision, &b.index.files[i].path, View::Changes, 0);
                    self.read_saved_report(request, w, cx);
                } else {
                    self.read_file_comparison(i, View::Changes, 0, w, cx);
                }
            }
            ChangeAction::Review(i) if key.capture && b.is_selected(i) => {
                self.apply_run_review(key, i, None, w, cx);
            }
            ChangeAction::Review(i) if !key.capture && b.selected == Some(i) => {
                if b.guide.as_ref().is_some_and(|g| g.steps.contains(&i)) {
                    self.verify_guide_mark(key, i, GuideMark::Toggle, w, cx);
                    return;
                }
                if !b.reviewed.insert(i) { b.reviewed.remove(&i); }
                b.rebuild(true);
            }
            ChangeAction::Versions(i) if b.is_selected(i) => {
                if b.versions.take().is_some() {
                    b.version = b.version.wrapping_add(1);
                } else {
                    self.read_file_versions(key, i, w, cx);
                }
            }
            ChangeAction::Jump(i, view, pages) if b.is_selected(i) => {
                if b.page_input.update(cx, |q, cx| q.marked_text_range(w, cx).is_some()) { return; }
                let Some(page) = b.page_input.read(cx).value().parse::<usize>().ok()
                    .filter(|n| (1..=pages).contains(n)) else {
                    self.status = format!("Enter a page number between 1 and {pages}.");
                    cx.notify();
                    return;
                };
                b.page_input.update(cx, |q, cx| q.set_value("", w, cx));
                if let Some((run, revision)) = &b.capture {
                    let request = version_request(run, revision, &b.index.files[i].path, view, page - 1);
                    self.read_saved_report(request, w, cx);
                } else {
                    self.read_file_comparison(i, view, page - 1, w, cx);
                }
            }
            ChangeAction::OpenVersion(i, position) if b.is_selected(i) => {
                let Some((run, revision)) = b.versions.as_ref().and_then(|v| v.as_ref().ok())
                    .and_then(|versions| versions.get(position)) else { return };
                let request = Request::Files { run: run.id.clone(), page: 0 };
                let expected = (revision.clone(), b.index.files[i].path.clone());
                self.read_bound_report(request, None, Some(expected), w, cx);
            }
            ChangeAction::Copy(i, page) if b.selected == Some(i) => {
                let label = if page.is_some() { "Review page copied." } else { "Relative path copied." };
                let text = page.unwrap_or_else(|| b.index.files[i].path.clone());
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                self.status = label.into();
            }
            ChangeAction::CopyChecklist => {
                let mut body = if b.capture.is_some() { "Captured prompt changes\n".to_string() }
                    else if b.all_files { "Workspace and deleted baseline files\n".to_string() }
                    else { "Refreshed workspace changes\n".to_string() };
                for &i in &b.matched {
                    let row = &b.index.files[i];
                    let check = if b.reviewed.contains(&i) { "x" } else { " " };
                    body.push_str(&format!("- [{check}] {} · {}\n", row.path.replace(['\r', '\n'], " "), row.label(false)));
                    if body.len() > 1_048_576 {
                        self.status = "Narrow the path filter to copy a shorter checklist.".into();
                        cx.notify();
                        return;
                    }
                }
                cx.write_to_clipboard(ClipboardItem::new_string(body));
                self.status = "Filtered review checklist copied.".into();
            }
            ChangeAction::Reset => {
                b.search.clear();
                b.filter = Filter::All;
                b.directory.clear();
                b.rebuild(false);
                b.query.update(cx, |field, cx| {
                    field.set_value("", w, cx);
                    field.focus(w, cx);
                });
            }
            _ => return,
        }
        cx.notify();
    }

    fn navigate_change_list(&mut self, key: ChangeKey, name: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.chat_selection_busy() { return false; }
        if key.capture && !matches!(self.reports.request, Some(Request::Files { .. })) { return false; }
        if !key.capture && self.navigation.refreshed_files.as_ref().is_some_and(|f| f.showing_comparison()) {
            return false;
        }
        let Some(b) = self.current_changes_mut(key) else { return false };
        if b.query.update(cx, |q, cx| q.marked_text_range(w, cx).is_some()) { return false; }
        // This listener belongs to a text input. Keep native caret movement
        // whenever the query contains any text, including trimmed spaces.
        if matches!(name, "left" | "right" | "home" | "end")
            && (!b.query.read(cx).value().is_empty() || b.visible.is_empty()) {
            return false;
        }
        let action = match name {
            "home" => ChangeAction::Cursor(0),
            "end" => ChangeAction::Cursor(b.visible.len().saturating_sub(1)),
            "right" => match b.visible.get(b.cursor) {
                Some(ChangeRow::Directory(name, _)) => ChangeAction::Directory(child_path(&b.directory, name)),
                _ => return false,
            },
            "left" | "escape" if b.showing_folders() && !b.directory.is_empty() =>
                ChangeAction::Directory(b.directory.rsplit_once('/').map_or("", |(parent, _)| parent).to_owned()),
            "up" => ChangeAction::Cursor(b.cursor.saturating_sub(1)),
            "down" => ChangeAction::Cursor(b.cursor + 1),
            "pageup" => ChangeAction::Cursor(b.cursor.saturating_sub(FILES_PER_PAGE)),
            "pagedown" => ChangeAction::Cursor(b.cursor + FILES_PER_PAGE),
            "escape" if !b.search.is_empty() => ChangeAction::Reset,
            "enter" => match b.visible.get(b.cursor) {
                Some(ChangeRow::Directory(name, _)) => ChangeAction::Directory(child_path(&b.directory, name)),
                Some(ChangeRow::File(i)) => ChangeAction::Open(*i),
                None => return false,
            },
            _ => return false,
        };
        self.change_action(key, action, w, cx);
        true
    }

    pub(super) fn change_browser_panel(&self, b: &ChangeBrowser, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_1().min_w_0().w_full();
        if !b.key.capture {
            panel = panel.child(change_button(b, "all-files",
                if b.all_files { "Show changed files only" } else { "Show all files" }.into(),
                ChangeAction::AllFiles, busy, cx).selected(b.all_files));
        }
        let count = if b.all_files || b.key.capture { b.index.files.len() } else {
            self.navigation.refreshed_files.as_ref().map_or(0, |f| f.reviewed_source().changes.len())
        };
        if !b.key.capture {
            panel = panel.child(b.obsolete_note_controls(busy, cx)).child(b.notes_copy_controls(busy, cx))
                .child(b.protected_notes_controls(busy, cx));
        }
        if count == 0 { return panel.child(if b.all_files { "No files in this workspace." }
            else { "There are no changes in this comparison." }); }
        let summary = format!("{} of {count} {} · {} · {} reviewed",
            b.matched.len(), if b.all_files { "files" } else { "changes" }, b.totals.label(), b.totals.reviewed);
        let summary = if b.all_files {
            format!("{summary} · {} changed", b.totals.changed)
        } else { summary };
        panel = panel.child(div().id(b.id("counts")).role(Role::Status).aria_label(summary.clone()).child(summary))
            .child(Input::new(&b.query).aria_label(if b.key.capture {
                "Filter captured file paths"
            } else { "Filter refreshed file paths" }));
        if !b.key.capture {
            panel = panel.child(guide_controls(b, None, busy, cx));
        }
        let mut filters = div().flex().flex_wrap().gap_1();
        for (i, (filter, label)) in [
            (Filter::All, "All changes"), (Filter::Added, "Added"), (Filter::Modified, "Modified"),
            (Filter::Deleted, "Deleted"), (Filter::Binary, "Binary"), (Filter::Remaining, "Unreviewed"),
            (Filter::Reviewed, "Reviewed"),
        ].into_iter().enumerate() {
            let label = if b.all_files && filter == Filter::All { "All files" } else { label };
            filters = filters.child(change_button(b, &format!("filter.{i}"), label.into(),
                ChangeAction::Filter(filter), busy, cx).selected(b.filter == filter));
        }
        if b.all_files {
            filters = filters.child(change_button(b, "unchanged", "Unchanged".into(),
                ChangeAction::Filter(Filter::Unchanged), busy, cx).selected(b.filter == Filter::Unchanged));
        }
        if !b.search.is_empty() {
            filters = filters.child(change_button(b, "group-search",
                if b.grouped_search { "Show flat results" } else { "Group by folder" }.into(),
                ChangeAction::GroupSearch, busy, cx));
        }
        if b.filter != Filter::All || !b.search.is_empty() || !b.directory.is_empty() {
            filters = filters.child(change_button(b, "reset", "Clear filters".into(), ChangeAction::Reset, busy, cx));
        }
        filters = filters.child(change_button(b, "checklist", "Copy filtered checklist".into(),
            ChangeAction::CopyChecklist, busy || b.matched.is_empty(), cx));
        panel = panel.child(filters);
        if b.showing_folders() && !b.directory.is_empty() {
            let parent = b.directory.rsplit_once('/').map_or("", |(parent, _)| parent);
            panel = panel.child(div().flex().flex_wrap().gap_1()
                .child(change_button(b, "root", "Root".into(), ChangeAction::Directory(String::new()), busy, cx))
                .child(change_button(b, "up", "Up a folder".into(), ChangeAction::Directory(parent.into()), busy, cx))
                .child(format!("{}/", b.directory)));
        }
        if b.visible.is_empty() { return panel.child("No files match these filters."); }
        panel = panel.child(if b.search.is_empty() {
            "In empty search, use ↑ ↓ or Home and End to browse, ← → for folders and Enter to open."
        } else {
            "Use ↑ ↓ to browse, Enter to open and Esc to go back. Filters and checklists cover all matching folders."
        });
        let start = b.cursor / FILES_PER_PAGE * FILES_PER_PAGE;
        let end = (start + FILES_PER_PAGE).min(b.visible.len());
        if b.visible.len() > FILES_PER_PAGE {
            panel = panel.child(div().flex().flex_wrap().gap_1()
                .child(change_button(b, "previous-list", "Previous files".into(),
                    ChangeAction::Cursor(start.saturating_sub(FILES_PER_PAGE)), busy || start == 0, cx))
                .child(format!("{}–{end} of {}", start + 1, b.visible.len()))
                .child(change_button(b, "more", "Next files".into(), ChangeAction::Cursor(end),
                    busy || end == b.visible.len(), cx)));
        }
        let mut rows = div().id(b.id("tree")).role(Role::Group).aria_label("Files and folders for review")
            .max_h(px(290.)).overflow_y_scroll().flex().flex_col().gap_1();
        for (pos, node) in b.visible.iter().enumerate().skip(start).take(FILES_PER_PAGE) {
            let (id, label, action) = match node {
                ChangeRow::Directory(name, totals) => (
                    format!("folder.{pos}"),
                    if b.all_files {
                        format!("› {name}/ · {} files · {} changed · {} · {} reviewed",
                            totals.files, totals.changed, totals.label(), totals.reviewed)
                    } else {
                        format!("› {name}/ · {} files · {} · {} reviewed", totals.files, totals.label(), totals.reviewed)
                    },
                    ChangeAction::Directory(child_path(&b.directory, name)),
                ),
                ChangeRow::File(i) => {
                    let row = &b.index.files[*i];
                    let name = if b.showing_folders() { row.path.rsplit('/').next().unwrap_or(&row.path) } else { &row.path };
                    let verb = if row.unchanged.is_some() { "Read" } else { "Compare" };
                    (if b.key.capture { format!("file.{i}") } else { format!("compare.{i}") },
                     format!("{verb} {name} · {}", row.label(b.reviewed.contains(i))), ChangeAction::Open(*i))
                }
            };
            if pos == b.cursor {
                panel = panel.child(div().id(b.id("cursor")).role(Role::Status)
                    .aria_label(label.clone()).child(format!("Selected · {label}")));
            }
            rows = rows.child(change_button(b, &id, label, action, busy, cx).selected(pos == b.cursor));
        }
        panel.child(rows)
    }

    pub(super) fn change_file_actions(&self, b: &ChangeBrowser, i: usize, body: &str, view: View, pages: usize,
        busy: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_1();
        let Some(entry) = b.index.files.get(i) else { return panel };
        let reviewed = b.reviewed.contains(&i);
        if b.guide.is_some() {
            panel = panel.child(guide_controls(b, Some(i), busy, cx));
        }
        let compact = b.key.capture && self.summary_diff_visible() && !self.chat_tools_expanded;
        let rank = b.index.ranks[i];
        let before = b.matched.partition_point(|&j| b.index.ranks[j] < rank);
        let after = b.matched.partition_point(|&j| b.index.ranks[j] <= rank);
        let previous = b.matched[..before].last().copied();
        let next = b.matched.get(after).copied();
        let unreviewed = b.matched.iter().copied().find(|&j| j != i && !b.reviewed.contains(&j));
        let mut tools = div().flex().flex_wrap().gap_1();
        for (id, label, target) in [
            ("previous-file", "Previous file", previous), ("next-file", "Next file", next),
            ("unreviewed", "First unreviewed", unreviewed),
        ] {
            if compact && (id != "unreviewed" || target.is_none()) { continue; }
            tools = tools.child(change_button(b, id, label.into(), ChangeAction::Open(target.unwrap_or(i)),
                busy || target.is_none(), cx).when(compact,|button| button.ghost().compact().rounded_full()));
        }
        let unavailable = b.key.capture && (self.busy() || !matches!(self.reports.page.as_ref(),
            Some(Page::File { item, .. }) if item.path == entry.path && item.review_token.is_some()));
        if !compact {
            tools = tools.child(change_button(b, "reviewed", if reviewed { "Mark unreviewed" } else { "Mark reviewed" }.into(),
                ChangeAction::Review(i), busy || unavailable
                    || b.guide.as_ref().is_some_and(|g| g.stale && g.steps.contains(&i)), cx));
        }
        let action = |id: &str, label: &str, action, cx: &mut Context<Self>| {
            change_button(b,id,label.into(),action,busy,cx).when(compact,|button|button.ghost().compact().rounded_full())
        };
        tools = tools.child(action("copy-path", "Copy path", ChangeAction::Copy(i, None), cx));
        if !body.is_empty() && !entry.binary {
            let label = if compact {"Copy page"} else if b.show_whitespace && b.diff_rows.is_some() { "Copy page without markers" } else { "Copy displayed page" };
            tools = tools.child(action("copy-page",label,ChangeAction::Copy(i, Some(body.to_owned())), cx));
        }
        if let Some(rows) = b.diff_rows {
            if !compact || b.hunks.starts.len()>1 {
                panel = panel.child(hunk_controls(b, i, busy, cx));
            }
            if !compact {
                panel = panel.child(format!("{rows} comparison rows · {}",
                    if b.full_context { "All lines" } else { "Three lines of context" }));
            }
            if entry.approximate {
                panel = panel.child("The changed section is shown as a replacement. Line counts are estimates.");
            }
            if b.show_whitespace && !compact {
                panel = panel.child("Changed rows show spaces (·), tabs (→) and other whitespace (◇) on a tinted background, including spacing around line-ending labels. No edits are hidden.");
            }
            let spaces = if compact {"Whitespace"} else if b.show_whitespace {"Hide whitespace markers"} else {"Show whitespace markers"};
            tools = tools.child(action("whitespace",spaces,ChangeAction::ToggleWhitespace(i),cx)
                .selected(compact && b.show_whitespace));
            let context = if compact {"Full context"} else if b.full_context {"Collapse unchanged lines"} else {"Show all lines"};
            tools = tools.child(action("context",context,ChangeAction::ShowContext(i),cx)
                .selected(compact && b.full_context));
        }
        if pages > 2 {
            tools = tools.child(div().w(px(96.)).child(Input::new(&b.page_input)
                .aria_label("File review page number")))
                .child(change_button(b, "jump", "Go to page".into(), ChangeAction::Jump(i, view, pages), busy, cx));
        }
        // Switch only between already inspected lists. Never open arbitrary
        // filesystem paths from a saved report or substitute another chat.
        let alternate = if b.key.capture {
            self.navigation.refreshed_files.as_ref().map(|f| &f.browser)
        } else { self.reports.browser.as_ref() };
        if let Some(other) = alternate.filter(|o| o.owner == b.owner) {
            if let Some(other_index) = other.matched.iter().copied()
                .find(|&j| other.index.files[j].path == entry.path)
            {
                let label = if b.key.capture { "Compare workspace version" } else { "Compare prompt version" };
                tools = tools.child(change_button(other, "same-file", label.into(),
                    ChangeAction::Open(other_index), busy || self.busy(), cx));
            }
        }
        if !compact {
            panel = panel.child(format!("{} · {} of {} reviewed in this filter", entry.label(reviewed),
                b.totals.reviewed, b.matched.len()));
        }
        tools = tools.child(action("versions", if b.versions.is_some() { "Hide file history" } else { "File history" },
            ChangeAction::Versions(i), cx));
        panel.child(tools).child(file_version_choices(b, i, busy, cx))
    }
}

fn return_folder_index(old: &str, parent: &str, rows: &[ChangeRow]) -> Option<usize> {
    let (from, child) = old.rsplit_once('/').unwrap_or(("", old));
    if from != parent || child.is_empty() { return None; }
    rows.iter().position(|row| matches!(row, ChangeRow::Directory(name, _) if name == child))
}

fn child_path(directory: &str, name: &str) -> String {
    if directory.is_empty() { name.into() } else { format!("{directory}/{name}") }
}

fn change_button(b: &ChangeBrowser, id: &str, label: String, action: ChangeAction,
    busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Button {
    let key = b.key;
    let version = b.version;
    Button::new(SharedString::from(b.id(id))).label(label).on_activate(busy,
        cx.listener(move |v, _, w, cx| {
            if v.current_changes_mut(key).is_some_and(|current| current.version == version) {
                v.change_action(key, action.clone(), w, cx);
            }
        }))
}
