/// Local-only review of one refreshed comparison. Indices refer to the immutable
/// changed prefix of ChangeIndex. Loading unchanged files only appends entries.
struct LocalGuide {
    revision: String,
    steps: Vec<usize>,
    notes: BTreeMap<usize, Entity<InputState>>,
    stale: bool,
}

fn guided_order(index: &ChangeIndex, matched: &[usize], reviewed: &BTreeSet<usize>) -> Vec<usize> {
    matched.iter().copied().filter(|i| {
        !reviewed.contains(i) && index.files.get(*i).is_some_and(|row| row.unchanged.is_none())
    }).collect()
}

fn next_guided(steps: &[usize], reviewed: &BTreeSet<usize>, after: Option<usize>) -> Option<usize> {
    let start = after.and_then(|i| steps.iter().position(|&step| step == i)).map_or(0, |p| p + 1);
    steps[start..].iter().chain(&steps[..start]).copied().find(|i| !reviewed.contains(i))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GuideMark { Toggle, Advance, Check }

impl LocalGuide {
    fn accepts(&self, revision: &str, i: usize) -> bool {
        !self.stale && self.revision == revision && self.steps.contains(&i)
    }

    fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.notes.values().any(|field| field.read(cx).focus_handle(cx).is_focused(w)
            && field.update(cx, |s, cx| s.marked_text_range(w, cx).is_some()))
    }


}

impl ChangeBrowser {
    pub(super) fn invalidate_guide(&mut self) {
        if let Some(guide) = &mut self.guide {
            guide.stale = true;
            self.version = self.version.wrapping_add(1);
        }
    }

    fn prepare_guide_note(&mut self, i: usize, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if let Some(g) = self.guide.as_mut().filter(|g| !g.stale && g.steps.contains(&i)) {
            g.notes.entry(i).or_insert_with(|| cx.new(|cx| {
                InputState::new(w, cx).placeholder("Optional local comment · 500 characters")
                    .validate(|s, _| s.chars().count() <= 500 && !s.chars().any(char::is_control))
            }));
        }
    }
}

fn guide_controls(b: &ChangeBrowser, current: Option<usize>, busy: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
    let mut panel = div().flex().flex_col().gap_1().min_w_0();
    let Some(g) = &b.guide else {
        let count = guided_order(&b.index, &b.matched, &b.reviewed).len();
        if count == 0 { return panel; }
        return panel.child(change_button(b, "guide.start", format!("Start guided review · {count} unreviewed changes"),
            ChangeAction::GuideStart, busy, cx))
            .child("Uses the current filters across all folders. Comments stay in this window and return after a matching file refresh.");
    };
    if b.recovered.count > 0 {
        let noun = if b.recovered.count == 1 { "comment" } else { "comments" };
        panel = panel.child(format!("Restored {} local {noun} for this revision.", b.recovered.count));
    }
    let remaining = g.steps.iter().filter(|i| !b.reviewed.contains(*i)).count();
    let step = current.and_then(|i| g.steps.iter().position(|&entry| entry == i));
    let progress = if g.stale {
        "Stale review · The revision could not be verified. Refresh project files to recheck your comments.".into()
    } else if remaining == 0 {
        "Guided review complete".to_string()
    } else if let Some(position) = step {
        format!("Step {} of {} · {remaining} remaining", position + 1, g.steps.len())
    } else {
        format!("Guided review · {remaining} of {} remaining", g.steps.len())
    };
    let label = format!("{progress} · Revision {}", g.revision.chars().take(12).collect::<String>());
    panel = panel.child(div().id(b.id("guide.status")).role(Role::Status).aria_label(label.clone()).child(label));
    if let Some(i) = current {
        if let Some(field) = g.notes.get(&i) {
            panel = panel.child(Input::new(field).disabled(busy || g.stale)
                .aria_label(format!("Local review comment for {}", b.index.files[i].path)));
        }
    }
    let mut actions = div().flex().flex_wrap().gap_1();
    if let Some(i) = current.filter(|_| step.is_some() && !g.stale) {
        actions = actions.child(change_button(b, "guide.check", "Recheck revision".into(),
            ChangeAction::GuideCheck(i), busy, cx));
    }
    if !g.stale && b.next_noted_file(cx).is_some() {
        actions = actions.child(change_button(b, "guide.noted", "Next commented file".into(),
            ChangeAction::GuideNoted, busy, cx));
    }
    if !g.stale && remaining > 0 {
        if let Some(i) = current.filter(|i| step.is_some() && !b.reviewed.contains(i)) {
            let label = if remaining == 1 { "Mark reviewed and finish" } else { "Mark reviewed and continue" };
            actions = actions.child(change_button(b, "guide.next", label.into(), ChangeAction::GuideNext(i), busy, cx));
        } else {
            actions = actions.child(change_button(b, "guide.resume", "Resume guided review".into(), ChangeAction::GuideResume, busy, cx));
        }
    }
    panel.child(actions).child("Local only · Comments are kept until this window closes.")
}

impl OrdinaryStartupView {
    pub(super) fn local_guide_open(&self) -> bool {
        self.navigation.refreshed_files.as_ref().is_some_and(|f|
            f.browser.guide.is_some() || f.browser.recovered.show_obsolete || f.browser.notes_copy.is_some() || f.browser.protected_notes.is_some())
            || self.reports.run_note.is_some()
    }

    fn open_guide_step(&mut self, key: ChangeKey, start: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.navigation.refreshed_files.as_ref().filter(|f| f.browser.key == key) else { return };
        let revision = files.reviewed_source().revision.clone();
        let Some(b) = self.current_changes_mut(key) else { return };
        if start {
            if b.guide.is_some() { return; }
            let steps = guided_order(&b.index, &b.matched, &b.reviewed);
            if steps.is_empty() { return; }
            b.guide = Some(LocalGuide { revision: revision.clone(), steps, notes: BTreeMap::new(), stale: false });
        }
        let Some(g) = b.guide.as_ref().filter(|g| !g.stale && g.revision == revision) else { return };
        let Some(i) = next_guided(&g.steps, &b.reviewed, if start { None } else { b.selected }) else { return };
        b.prepare_guide_note(i, w, cx);
        b.choose(i);
        self.read_file_comparison(i, View::Changes, 0, w, cx);
    }

    fn verify_guide_mark(&mut self, key: ChangeKey, i: usize, action: GuideMark, w: &mut Window, cx: &mut Context<Self>) {
        let Some(files) = self.navigation.refreshed_files.as_ref().filter(|f| {
            f.browser.key == key && f.showing_comparison() && f.browser.is_selected(i)
        }) else { return };
        let source = files.reviewed_source().clone();
        let Some(g) = files.browser.guide.as_ref() else { return };
        if !g.accepts(&source.revision, i) { return; }
        let version = files.browser.version;
        let expected = source.clone();
        self.loading = true;
        self.status = "Verifying the reviewed change…".into();
        let job = cx.background_executor().spawn(async move {
            source.read_change(i, View::Changes, 0, Instant::now() + Duration::from_secs(35)).is_ok()
        });
        cx.spawn_in(w, async move |this, cx| {
            let valid = job.await;
            let _ = this.update_in(cx, |v, w, cx| {
                v.loading = false;
                cx.notify();
                if !v.navigation.refreshed_files.as_ref().is_some_and(|f| {
                    f.showing_comparison() && Arc::ptr_eq(f.reviewed_source(), &expected)
                }) { return; }
                let Some(b) = v.current_changes_mut(key) else { return };
                if !valid {
                    b.invalidate_guide();
                    v.status = "The review is stale. Refresh project files to recheck your comments.".into();
                    return;
                }
                if b.version != version || !b.is_selected(i) || !b.guide.as_ref().is_some_and(|g|
                    g.accepts(&expected.revision, i)) { return; }
                if action == GuideMark::Check {
                    v.status = "The current project still matches this review.".into();
                    return;
                }
                if !b.reviewed.insert(i) && action == GuideMark::Toggle { b.reviewed.remove(&i); }
                b.rebuild(true);
                v.status = "Local review updated.".into();
                if action == GuideMark::Advance { v.open_guide_step(key, false, w, cx); }
            });
        }).detach();
        cx.notify();
    }
}

#[cfg(test)]
mod guided_review_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn guided_review_freezes_filtered_unreviewed_changes_in_path_order() {
        let row = |path: &str, unchanged: bool| ChangeEntry {
            path: path.into(), search: path.to_lowercase(), status: "modified".into(),
            binary: false, counts: None, approximate: false, unchanged: unchanged.then(String::new),
        };
        let index = ChangeIndex::sorted(vec![
            row("z.rs", false), row("A.rs", false), row("sub/c.rs", true),
            row("b.rs", false), row("ignored.rs", false),
        ]);
        let mut filtered = index.order.clone();
        filtered.retain(|&i| i != 4);
        let steps = guided_order(&index, &filtered, &BTreeSet::from([3]));
        filtered.clear();
        assert_eq!(steps, [1, 0]);
    }

    #[::core::prelude::v1::test]
    fn guided_review_wraps_once_skips_marks_and_finishes() {
        let steps = [3, 0, 8];
        let marks = BTreeSet::from([0, 8]);
        assert_eq!(next_guided(&steps, &marks, Some(8)), Some(3));
        assert_eq!(next_guided(&steps, &marks, None), Some(3));
        assert_eq!(next_guided(&steps, &BTreeSet::from(steps), Some(8)), None);
        assert_eq!(next_guided(&[], &marks, None), None);
    }

    #[::core::prelude::v1::test]
    fn guided_review_rejects_changed_revision_stale_or_unlisted_steps() {
        let mut g = LocalGuide {
            revision: "a".repeat(64), steps: vec![1, 3], notes: BTreeMap::new(), stale: false,
        };
        assert!(g.accepts(&"a".repeat(64), 1));
        assert!(!g.accepts(&"b".repeat(64), 1));
        assert!(!g.accepts(&"a".repeat(64), 2));
        g.stale = true;
        assert!(!g.accepts(&"a".repeat(64), 1));
    }
}
