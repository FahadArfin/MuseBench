include!("ordinary_startup_git_conflict.rs");

const WORKTREE_PAGE_SIZE: usize = 8;

#[derive(Clone, Copy, PartialEq, Eq)]
enum CheckoutFilter {
    All,
    Ready,
    Archived,
    Attention,
}

struct WorktreePicker {
    owner: Selection,
    source_head: Option<String>,
    query: Entity<InputState>,
    _watch: Subscription,
    filter: CheckoutFilter,
    page: usize,
    conflict_selection: Option<ConflictSelection>,
    conflict_pages: Option<ConflictPages>,
    generation: Arc<()>,
    comparison: Option<GitCompare>,
}

include!("ordinary_startup_git_commit_diff.rs");
include!("ordinary_startup_git_history.rs");
include!("ordinary_startup_git_changed.rs");

include!("ordinary_startup_local_commit.rs");

struct GitCompare {
    status_focus: FocusHandle,
    local_commit: Option<LocalCommitFields>,
    revisions: Option<CommitFields>,
    choice: Arc<SavedWorktreeChoice>,
    path: Entity<InputState>,
    _watch: Subscription,
    request: Arc<()>,
    result: Option<GitCompareResult>,
    files: Option<GitFilesPage>,
    listed_path: Option<(String, String)>,
}

struct GitFilesPage { paths:Vec<String>, start:usize, more:bool, excluded:bool, fingerprint:String }

fn git_listed_path_invalidated(listed: Option<&(String, String)>, value: &str, fingerprint: Option<&str>) -> bool {
    listed.is_some_and(|(path, prior)| path == value && fingerprint != Some(prior.as_str()))
}

fn git_listed_path_obsolete(listed: Option<&(String, String)>, value: &str, fingerprint: &str) -> bool {
    listed.is_some_and(|(path, prior)| path == value && prior != fingerprint)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_listed_path_reset_preserves_manual_input() {
    let listed = ("src/main.rs".to_owned(), "old".to_owned());
    assert!(!git_listed_path_obsolete(Some(&listed), "src/main.rs", "old"));
    assert!(git_listed_path_obsolete(Some(&listed), "src/main.rs", "new"));
    assert!(!git_listed_path_obsolete(Some(&listed), "manual.rs", "new"));
    assert!(!git_listed_path_obsolete(None, "manual.rs", "new"));
    assert!(git_listed_path_invalidated(Some(&listed), "src/main.rs", None));
    assert!(!git_listed_path_invalidated(Some(&listed), "manual.rs", None));
    assert!(!git_listed_path_invalidated(Some(&listed), "src/main.rs", Some("old")));
}


struct GitCompareResult { new_file: bool, stage_token: Option<[u8;32]>, stage_delete: bool, show_stage_preview: bool, unstage_token: Option<[u8;32]>, unstage_preview: bool, show_unstage_preview: bool, commits: Option<(String, String)>, path:String, text:zeroize::Zeroizing<String>, page:usize, pages:usize, fingerprint:String,
    hunks:Vec<(usize,usize,&'static str)>, selected:Option<usize> }
#[derive(Clone, Copy)]
enum GitJump { First, Page(usize), Hunk(usize) }
fn git_jump(jump: GitJump, hunks:&[(usize,usize,&str)], pages:usize) -> (usize,Option<usize>) {
    match jump {
        GitJump::First => hunks.first().map_or((0,None),|h|(h.0,Some(0))),
        GitJump::Page(p) => (p.min(pages.saturating_sub(1)),None),
        GitJump::Hunk(i) => hunks.get(i).map_or((0,None),|h|(h.0,Some(i))),
    }
}
fn git_comparison_status(result: &GitCompareResult) -> String {
    let mut message = format!("{} · comparison page {} of {}", result.path, result.page + 1, result.pages);
    if let Some((i, (_, row, section))) = result.selected.and_then(|i| result.hunks.get(i).map(|h| (i, h))) {
        message.push_str(&format!(" · Change {} of {} · {} · line {} on this page", i + 1, result.hunks.len(), section, row + 1));
    } else if result.hunks.is_empty() {
        message.push_str(" · No text changes available");
    }
    message
}

// An unselected page can jump to its first change. Previous requires an
// actual selection, and a selected first change cannot move backwards.
fn git_change_targets(selected: Option<usize>, count: usize) -> (Option<GitJump>, Option<GitJump>, Option<GitJump>) {
    if count == 0 || selected.is_some_and(|i| i >= count) { return (None, None, None); }
    let first = (selected != Some(0)).then_some(GitJump::Hunk(0));
    let previous = selected.and_then(|i| i.checked_sub(1)).map(GitJump::Hunk);
    let next = match selected {
        None => Some(GitJump::Hunk(0)),
        Some(i) if i + 1 < count => Some(GitJump::Hunk(i + 1)),
        _ => None,
    };
    (first, previous, next)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_change_navigation_announces_and_bounds_selection() {
    let targets = |selected, count| {
        let (a,b,c) = git_change_targets(selected, count);
        let index = |jump| match jump { Some(GitJump::Hunk(i)) => Some(i), _ => None };
        (index(a),index(b),index(c))
    };
    assert_eq!(targets(None, 0), (None,None,None));
    assert_eq!(targets(None, 2), (Some(0),None,Some(0)));
    assert_eq!(targets(Some(0), 2), (None,None,Some(1)));
    assert_eq!(targets(Some(1), 2), (Some(0),Some(0),None));
    assert_eq!(targets(Some(2), 2), (None,None,None));
    let result = GitCompareResult {
        new_file:false,stage_token:None,stage_delete:false,show_stage_preview:false,
        unstage_token:None,unstage_preview:false,show_unstage_preview:false,commits:None,
        path:"src/main.rs".into(),text:zeroize::Zeroizing::new(String::new()),page:2,pages:4,
        fingerprint:"reviewed".into(),hunks:vec![(2,4,"staged")],selected:Some(0)
    };
    assert_eq!(git_comparison_status(&result), "src/main.rs · comparison page 3 of 4 · Change 1 of 1 · staged · line 5 on this page");
    assert_eq!(result.fingerprint, "reviewed");
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_hunk_targets_are_bounded() {
    let h = [(2,3,"staged"),(5,1,"unstaged")];
    assert_eq!(git_jump(GitJump::First,&h,6),(2,Some(0)));
    assert_eq!(git_jump(GitJump::Hunk(1),&h,6),(5,Some(1)));
    assert_eq!(git_jump(GitJump::Page(99),&h,6),(5,None));
    assert_eq!(git_jump(GitJump::First,&[],1),(0,None));
}

fn git_empty_presence_body(before: Option<&str>, after: Option<&str>, body: String) -> String {
    if before.is_some() != after.is_some() && before.unwrap_or("").is_empty() && after.unwrap_or("").is_empty() {
        "Both text payloads are empty; file presence differs.".into()
    } else { body }
}

fn git_side_label(text: Option<&str>, nontext: bool) -> &'static str {
    if nontext { "non-text; unavailable" } else if text.is_some() { "text available" } else { "absent" }
}

// Presence is distinct from an empty file. Non-text sides never imply
// equality, even when both are unavailable; a verified staged mode change
// can still be reported independently of the text comparison.
fn git_change_label(before: Option<&str>, after: Option<&str>, before_nontext: bool,
    after_nontext: bool, mode_changed: bool) -> &'static str {
    if before_nontext || after_nontext {
        if mode_changed { "Mode changed; text comparison unavailable" }
        else { "Change status unavailable: non-text side" }
    } else if before != after || mode_changed {
        "Changed"
    } else {
        "No text or presence change"
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_change_labels_distinguish_presence_modes_and_unavailable_sides() {
    assert_eq!(git_change_label(Some("same"),Some("same"),false,false,false), "No text or presence change");
    assert_eq!(git_change_label(Some("same"),Some("same"),false,false,true), "Changed");
    assert_eq!(git_change_label(None,Some(""),false,false,false), "Changed");
    assert_eq!(git_change_label(Some("a\n"),Some("a\r\n"),false,false,false), "Changed");
    assert_eq!(git_change_label(None,None,true,true,false), "Change status unavailable: non-text side");
    assert_eq!(git_change_label(None,Some("x"),true,false,true), "Mode changed; text comparison unavailable");
}

fn git_pair_label(before_nontext: bool, after_nontext: bool, counts: Option<(u64,u64,bool,usize)>) -> String {
    if before_nontext || after_nontext {
        "Text comparison unavailable; readable side is shown against an empty placeholder, not as changes".into()
    } else { git_count_label(counts) }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_nontext_is_not_reported_as_absent_or_a_real_diff() {
    assert_eq!(git_side_label(None, true), "non-text; unavailable");
    assert_eq!(git_side_label(None, false), "absent");
    assert_eq!(git_side_label(Some(""), false), "text available");
    assert!(git_pair_label(true, false, Some((2,0,false,1))).contains("not as changes"));
    assert_eq!(git_pair_label(false, false, Some((2,0,false,1))), "+2 / -0 lines");
}

fn git_staged_review_extent(page: usize, pages: usize, nontext: bool, counts: Option<(u64,u64,bool,usize)>) -> String {
    let position = if page < pages {
        format!("Staged page {} of {pages}", page + 1)
    } else {
        format!("No staged page on this comparison page (staged pages: {pages})")
    };
    let limit = if nontext {
        "Text comparison unavailable; readable content is shown against a placeholder"
    } else if counts.is_none() {
        "Text comparison unavailable"
    } else if counts.is_some_and(|(_,_,approximate,_)| approximate) {
        "Comparison limit reached; change counts are approximate"
    } else {
        "Unchanged lines may be folded"
    };
    format!("{position} · {limit}. Unstage affects the entire index entry.")
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_unstage_review_labels_real_multipage_and_unavailable_comparisons() {
    use musebench_platform::ordinary_profile::OrdinarySavedReports;
    let before = (0..320).map(|i| format!("old-{i}\n")).collect::<String>();
    let after = (0..320).map(|i| format!("new-{i}\n")).collect::<String>();
    let (_, pages, counts) = OrdinarySavedReports::diff_page(&before, &after, 0, false);
    assert!(pages > 1);
    let first = git_staged_review_extent(0, pages, false, counts);
    let last = git_staged_review_extent(pages - 1, pages, false, counts);
    assert!(first.contains(&format!("Staged page 1 of {pages}")));
    assert!(last.contains(&format!("Staged page {pages} of {pages}")));
    assert!(git_staged_review_extent(pages, pages, false, counts).contains("No staged page"));
    assert!(git_staged_review_extent(0, 1, true, counts).contains("placeholder"));
    assert!(git_staged_review_extent(0, 1, false, Some((2, 3, true, 4))).contains("approximate"));
    assert!(git_staged_review_extent(0, 1, false, None).contains("unavailable"));
}

fn git_count_label(counts: Option<(u64,u64,bool,usize)>) -> String {
    match counts {
        Some((added,removed,false,_)) => format!("+{added} / -{removed} lines"),
        Some((_,_,true,_)) => "Exact line counts unavailable: comparison limit reached; displayed changes are approximate".into(),
        None => "Line counts unavailable: comparison limit reached".into(),
    }
}
fn git_mode_label(before: Option<u32>, after: Option<u32>) -> String {
    match (before,after) {
        (Some(a),Some(b)) if a == b => format!("Mode unchanged: {a:o}"),
        (Some(a),Some(b)) => format!("Mode changed: {a:o} → {b:o}"),
        (None,Some(b)) => format!("Mode added: {b:o}"),
        (Some(a),None) => format!("Mode removed: {a:o}"),
        (None,None) => "Mode unavailable".into(),
    }
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn git_side_stats_distinguish_exact_limits_and_modes() {
    assert_eq!(git_count_label(Some((3,2,false,10))), "+3 / -2 lines");
    assert!(git_count_label(Some((3,2,true,10))).contains("Exact line counts unavailable"));
    assert!(git_count_label(None).contains("unavailable"));
    assert_eq!(git_mode_label(Some(0o100644),Some(0o100755)), "Mode changed: 100644 → 100755");
    assert_eq!(git_mode_label(None,Some(0o100644)), "Mode added: 100644");
    assert_eq!(git_mode_label(Some(0o100644),None), "Mode removed: 100644");
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_side_stats_use_actual_bounded_diff_counts() {
    use musebench_platform::ordinary_profile::OrdinarySavedReports;
    let mut starts = Vec::new();
    let (_,_,counts) = OrdinarySavedReports::diff_page_with_hunks("one\ntwo\n", "one\nthree\nfour\n", 0, false, &mut starts);
    assert_eq!(git_count_label(counts), "+2 / -1 lines");
    let before = (0..1600).map(|i| format!("before-{i}\n")).collect::<String>();
    let after = (0..1600).map(|i| format!("after-{i}\n")).collect::<String>();
    let (_,_,counts) = OrdinarySavedReports::diff_page_with_hunks(&before, &after, 0, false, &mut starts);
    assert!(git_count_label(counts).contains("Exact line counts unavailable"));
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_empty_file_is_not_described_as_identical_to_absence() {
    assert_eq!(git_empty_presence_body(None, Some(""), "identical".into()), "Both text payloads are empty; file presence differs.");
    assert_eq!(git_empty_presence_body(Some(""), Some(""), "identical".into()), "identical");
    assert_eq!(git_empty_presence_body(Some("a"), None, "change".into()), "change");
}

fn git_file_targets(current: Option<usize>, total: usize) -> (Option<usize>,Option<usize>) {
    let previous=current.and_then(|i|i.checked_sub(1));
    let next=current.map_or(Some(0),|i|i.checked_add(1)).filter(|i|*i<total);
    (previous,next)
}
#[cfg(test)]
#[::core::prelude::v1::test]
fn git_file_navigation_is_bounded() {
    assert_eq!(git_file_targets(None,0),(None,None));
    assert_eq!(git_file_targets(None,2),(None,Some(0)));
    assert_eq!(git_file_targets(Some(0),2),(None,Some(1)));
    assert_eq!(git_file_targets(Some(1),2),(Some(0),None));
}

fn git_compare_path(value: &str) -> bool {
    !value.is_empty() && value.len() <= 1024 && !value.chars().any(char::is_control)
        && !value.contains('\\') && !value.starts_with('/')
        && value.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_compare_path_requires_a_relative_concrete_path() {
    assert!(git_compare_path("src/main.rs"));
    for path in ["", "../secret", "/absolute", "x//y", "a\\b", "x/./y"] {
        assert!(!git_compare_path(path));
    }
}

// A missing observation is not a lock. Archive inspection still checks Git
// before presenting a review, and execution checks again.
fn archive_lock_feedback(lock: Option<bool>) -> (bool, Option<&'static str>) {
    match lock {
        Some(true) => (true, Some(
            "Archive review unavailable. Git reported a lock at the last check. If the lock has changed, choose Refresh checkout branches.",
        )),
        None => (false, Some(
            "Git lock status is unknown. Archive review will check again before showing the files.",
        )),
        Some(false) => (false, None),
    }
}

fn inspection_time(value: Option<std::time::SystemTime>) -> String {
    match value {
        Some(time) => {
            let utc: chrono::DateTime<chrono::Utc> = time.into();
            format!("Inspection completed {}", utc.format("%Y-%m-%d %H:%M:%S UTC"))
        }
        None => "Inspection time unavailable".into(),
    }
}

fn checkout_metadata(choice: &SavedWorktreeChoice) -> String {
    let lock = match choice.lock_at_inspection() {
        Some(true) => "Git locked",
        Some(false) => "No Git lock",
        None => "Git lock unknown",
    };
    let chats = match choice.listed_chats() {
        Some(1) => "1 listed chat".to_owned(),
        Some(n) => format!("{n} listed chats"),
        None => "Listed chats unknown".to_owned(),
    };
    let indexed = match choice.index_differs_at_inspection() {
        Some((_,true)) => "Tracked paths or bytes differ from index",
        Some((0,false)) => "No tracked entries in index",
        Some((_,false)) => "Tracked paths and bytes match index",
        None => "Tracked byte status unknown",
    };
    let staged = match choice.staged_at_inspection() {
        Some(true) => "Index differs from HEAD",
        Some(false) => "Index matches HEAD",
        None => "Staged status unknown",
    };
    let untracked = choice.untracked_at_inspection().map_or_else(|| "Eligible untracked count unknown".into(),
        |count| format!("{count} eligible untracked files"));
    let conflicts = match choice.conflicts_at_inspection() {
        Some((0,_)) => "No unmerged paths".to_owned(),
        Some((count,paths)) if paths.is_empty() => format!("{count} unmerged paths"),
        Some((count,paths)) => format!("{count} unmerged paths · {}", paths.iter().map(|(path,_)| path.as_str()).collect::<Vec<_>>().join(", ")),
        None => "Unmerged paths unknown".to_owned(),
    };
    let when = inspection_time(choice.inspected_at());
    format!("{when} · {lock} · {chats} · {indexed} · {staged} · {untracked} · {conflicts}")
}

fn conflict_stage_summary(stages: u8) -> String {
    let state = |bit| if stages & bit != 0 { "present" } else { "missing" };
    format!("Base (stage 1): {} · Ours (stage 2): {} · Theirs (stage 3): {}", state(2), state(4), state(8))
}

fn checkout_can_clear(raw_query: &str, filter: CheckoutFilter) -> bool {
    !raw_query.is_empty() || filter != CheckoutFilter::All
}

fn checkout_query(value: &str) -> String {
    value.trim().replace('\\', "/").to_lowercase()
}

fn checkout_matches(needle: &str, fields: &[&str]) -> bool {
    needle.is_empty() || fields.iter().any(|value| checkout_query(value).contains(needle))
}

fn checkout_range(page: usize, count: usize) -> std::ops::Range<usize> {
    let last = count.saturating_sub(1) / WORKTREE_PAGE_SIZE;
    let start = page.min(last) * WORKTREE_PAGE_SIZE;
    start..start.saturating_add(WORKTREE_PAGE_SIZE).min(count)
}

enum CheckoutRow<'a> {
    Blocked(&'a str),
    Choice(&'a Arc<SavedWorktreeChoice>),
}

impl CheckoutRow<'_> {
    fn status(&self) -> CheckoutFilter {
        match self {
            Self::Blocked(_) => CheckoutFilter::Attention,
            Self::Choice(c) if c.incomplete() || c.recovery_only() => CheckoutFilter::Attention,
            Self::Choice(c) if c.archived() => CheckoutFilter::Archived,
            Self::Choice(_) => CheckoutFilter::Ready,
        }
    }

    fn matches(&self, needle: &str) -> bool {
        match self {
            Self::Blocked(text) => checkout_matches(needle, &[text]),
            Self::Choice(c) => checkout_matches(needle, &[c.branch(), c.path(), c.base(), c.commit(),
                c.archive_commit().unwrap_or_default()]),
        }
    }
}

impl WorktreePicker {
    fn new(owner: Selection, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| InputState::new(w, cx)
            .placeholder("Filter branch, folder, base or commit")
            .validate(|text, _| text.encode_utf16().count() <= 500 && !text.chars().any(char::is_control)));
        let watch = cx.subscribe_in(&query, w, |view, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(picker) = &mut view.navigation.worktree_picker {
                    if picker.query.entity_id() == input.entity_id() {
                        picker.reset_page();
                        cx.notify();
                    }
                }
            }
        });
        Self {owner, source_head: None, query, _watch: watch, filter: CheckoutFilter::All, page: 0, conflict_selection: None, conflict_pages: None, generation: Arc::new(()), comparison: None}
    }

    fn reset_page(&mut self) {
        self.page = 0;
        self.conflict_selection = None;
        self.conflict_pages = None;
        self.comparison = None;
        self.generation = Arc::new(());
    }
}

impl OrdinaryStartupView {
    fn refresh_git_files(&mut self, choice:Arc<SavedWorktreeChoice>, generation:Arc<()>, start:usize, expected:Option<String>, window:&mut Window, cx:&mut Context<Self>) {
        if !self.current_checkout_page(&generation) || self.busy() || !self.navigation.worktrees.iter().any(|row|Arc::ptr_eq(row,&choice)) { return; }
        let Some(compare)=self.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) else {return;};
        if !Arc::ptr_eq(&compare.choice,&choice) {return;}
        compare.files=None; compare.result=None; compare.request=Arc::new(());
        let token=compare.request.clone(); let expected_choice=choice.clone(); let expected_fingerprint=expected; let git_load = self.git_load.begin();
        let task=cx.background_executor().spawn(async move {choice.changed_git_files_page(start,expected_fingerprint.as_deref(),Instant::now()+Duration::from_secs(15))});
        cx.spawn_in(window,async move |view,cx| {
            let result=task.await;
            let _=view.update_in(cx,|view,window,cx| {
                if !view.git_load.finish(&git_load) { return; }
                if !view.current_checkout_page(&generation) || !view.navigation.worktrees.iter().any(|row|Arc::ptr_eq(row,&expected_choice)) {cx.notify();return;}
                let Some(compare)=view.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) else {cx.notify();return;};
                if !Arc::ptr_eq(&compare.choice,&expected_choice) || !Arc::ptr_eq(&compare.request,&token) {cx.notify();return;}
                match result {
                    Ok((paths,more,excluded,fingerprint))=>{
                        if git_listed_path_obsolete(compare.listed_path.as_ref(), compare.path.read(cx).value().as_ref(), &fingerprint) {
                            compare.listed_path = None;
                            compare.path.update(cx, |input, cx| input.set_value(String::new(), window, cx));
                        }
                        compare.files=Some(GitFilesPage { paths,start,more,excluded,fingerprint });
                    },
                    Err(musebench_platform::ordinary_profile::ChangedFilesPageError::Stale)=>{
                        if git_listed_path_invalidated(compare.listed_path.as_ref(), compare.path.read(cx).value().as_ref(), None) {
                            compare.listed_path = None;
                            compare.path.update(cx, |input, cx| input.set_value(String::new(), window, cx));
                        }
                        view.status="Checkout or index changed during inspection. Find changed tracked files again, or refresh worktrees if the checkout changed.".into();
                    },
                    Err(musebench_platform::ordinary_profile::ChangedFilesPageError::Unsupported)=>view.status="This repository format or its protected paths cannot be listed safely. Refresh worktrees or review a known relative path.".into(),
                    Err(musebench_platform::ordinary_profile::ChangedFilesPageError::ScanLimit)=>view.status="The scan reached its size or time limit. No complete list is available. Retry or review a known relative path.".into(),
                    Err(musebench_platform::ordinary_profile::ChangedFilesPageError::Unknown)=>view.status="Checkout inspection could not be confirmed. Refresh worktrees before retrying.".into(),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    // Every page rereads the selected checkout under the backend's authority.
    fn review_git_path(&mut self, choice: Arc<SavedWorktreeChoice>, generation: Arc<()>,
        field: Entity<InputState>, path: String, new_file: bool, jump: GitJump, previous: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.current_checkout_page(&generation) || self.busy() || !git_compare_path(&path)
            || !self.navigation.worktrees.iter().any(|row| Arc::ptr_eq(row, &choice)) { return; }
        let Some(compare)=self.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) else {return;};
        if !Arc::ptr_eq(&compare.choice,&choice) || compare.path.entity_id()!=field.entity_id()
            || field.read(cx).value().as_ref()!=path.as_str() { return; }
        if field.update(cx, |i,cx| i.marked_text_range(window,cx).is_some()) { return; }
        let commits = if let Some(fields) = &compare.revisions {
            if [&fields.base, &fields.tip].into_iter().any(|input|
                input.update(cx, |i,cx| i.marked_text_range(window,cx).is_some())) { return; }
            let Some(ids) = fields.ids(cx) else { return };
            Some(ids)
        } else { None };
        if let Some(prior) = &previous {
            if !compare.result.as_ref().is_some_and(|r|
                r.path == path && r.new_file == new_file && r.commits == commits && &r.fingerprint == prior) { return; }
        }
        if new_file && (commits.is_some() || !choice.selected_checkout() || choice.lock_at_inspection() != Some(false)) { return; }
        let keep_stage = previous.is_some() && compare.result.as_ref().is_some_and(|r| r.show_stage_preview);
        let keep_preview = previous.is_some() && compare.result.as_ref()
            .is_some_and(|result| result.unstage_preview && result.show_unstage_preview);
        let revisions = commits.clone();
        compare.result=None;
        compare.request=Arc::new(());
        let token=compare.request.clone();
        let expected = choice.clone(); let input = field.clone(); let requested = path.clone();
        let git_load = self.git_load.begin();
        let task = cx.background_executor().spawn(async move {
            use sha2::{Digest,Sha256};
            if let Some((base, tip)) = revisions {
                return choice.compare_git_commits(&requested, &base, &tip, Instant::now() + Duration::from_secs(15))
                    .map(|result| git_commit_diff(result, jump, previous));
            }
            let deadline = Instant::now() + Duration::from_secs(15);
            let review = if new_file { choice.review_new_git_file(&requested, deadline) }
                else { choice.compare_git_file(&requested, deadline) };
            review.map(|result| {
                let fingerprint = format!("{:x}",Sha256::digest(serde_json::to_vec(&(&result.path,&result.head,&result.index,&result.worktree,result.unstage_token,result.stage_token,result.head_mode,result.index_mode,result.head_nontext,result.index_nontext,result.worktree_nontext)).unwrap_or_default()));
                let changed = previous.as_ref().is_some_and(|old| old != &fingerprint);
                let (head,index,work)=(result.head.as_deref().unwrap_or(""),result.index.as_deref().unwrap_or(""),result.worktree.as_deref().unwrap_or(""));
                let mut staged=Vec::new(); let mut unstaged=Vec::new();
                let (_,sp,staged_counts) = musebench_platform::ordinary_profile::OrdinarySavedReports::diff_page_with_hunks(head,index,0,false,&mut staged);
                let (_,up,unstaged_counts) = musebench_platform::ordinary_profile::OrdinarySavedReports::diff_page_with_hunks(index,work,0,false,&mut unstaged);
                let pages=sp.max(up).max(1);
                // Placeholder renderings provide paged text, not changed hunks.
                if result.head_nontext || result.index_nontext { staged.clear(); }
                if result.index_nontext || result.worktree_nontext { unstaged.clear(); }
                let mut hunks:Vec<_>=staged.into_iter().map(|(p,r)|(p,r,"staged")).chain(unstaged.into_iter().map(|(p,r)|(p,r,"unstaged"))).collect();
                hunks.sort_unstable();
                let (page,selected)=git_jump(if changed {GitJump::First}else{jump},&hunks,pages);
                let mut scratch=Vec::new();
                let (staged,_,_)=musebench_platform::ordinary_profile::OrdinarySavedReports::diff_page_with_hunks(head,index,page,false,&mut scratch);
                let (unstaged,_,_)=musebench_platform::ordinary_profile::OrdinarySavedReports::diff_page_with_hunks(index,work,page,false,&mut scratch);
                let staged=if result.head_nontext || result.index_nontext { staged } else { git_empty_presence_body(result.head.as_deref(), result.index.as_deref(), staged) };
                let unstaged=if result.index_nontext || result.worktree_nontext { unstaged } else { git_empty_presence_body(result.index.as_deref(), result.worktree.as_deref(), unstaged) };
                let staged_state=git_change_label(result.head.as_deref(),result.index.as_deref(),
                    result.head_nontext,result.index_nontext,result.head_mode != result.index_mode);
                let unstaged_state=git_change_label(result.index.as_deref(),result.worktree.as_deref(),
                    result.index_nontext,result.worktree_nontext,false);
                let extent=git_staged_review_extent(page,sp,result.head_nontext || result.index_nontext,staged_counts);
                let text=format!("{extent}\n{}HEAD: {} · index: {} · working file: {}\nStaged (HEAD → index; {} pages) · {} · {} · {}\n{}\nUnstaged (index → working file; {} pages) · {} · {} · Working-file mode not inspected\n{}",
                    if changed {"File changed; comparison reset to the first page.\n"}else{""},
                    git_side_label(result.head.as_deref(),result.head_nontext),git_side_label(result.index.as_deref(),result.index_nontext),git_side_label(result.worktree.as_deref(),result.worktree_nontext),
                    sp,staged_state,git_pair_label(result.head_nontext,result.index_nontext,staged_counts),git_mode_label(result.head_mode,result.index_mode),
                    if page<sp {staged.as_str()}else{"No more staged pages."},
                    up,unstaged_state,git_pair_label(result.index_nontext,result.worktree_nontext,unstaged_counts),if page<up {unstaged.as_str()}else{"No more unstaged pages."});
                GitCompareResult {new_file,stage_token:result.stage_token,stage_delete:result.worktree.is_none(),
                    show_stage_preview:keep_stage && !changed && result.stage_token.is_some(),unstage_token:result.unstage_token,unstage_preview:result.unstage_preview,show_unstage_preview:keep_preview && !changed && result.unstage_preview,commits:None,path:result.path,text:zeroize::Zeroizing::new(text),page,pages,fingerprint,hunks,selected}
            })
        });
        cx.spawn_in(window, async move |view,cx| {
            let result = task.await;
            let _ = view.update(cx, |view,cx| {
                if !view.git_load.finish(&git_load) { return; }
                if !view.current_checkout_page(&generation) || !view.navigation.worktrees.iter().any(|row| Arc::ptr_eq(row, &expected)) { cx.notify(); return; }
                let current = view.navigation.worktree_picker.as_ref().and_then(|p| p.comparison.as_ref())
                    .is_some_and(|c| Arc::ptr_eq(&c.choice,&expected) && c.path.entity_id()==input.entity_id()
                        && Arc::ptr_eq(&c.request,&token) && c.path.read(cx).value().as_ref()==path.as_str()
                        && c.revisions.as_ref().and_then(|r| r.ids(cx)) == commits);
                if !current { cx.notify(); return; }
                let result = match result {
                    Ok(result) if result.path == path && result.commits == commits => Some(result),
                    _ if commits.is_some() => {
                        view.status = "Could not verify both local commits and the selected path. Check the full IDs and path, then refresh the checkout.".into();
                        None
                    }
                    _ if new_file => {
                        view.status = "New file unavailable. Check the exact relative path, local ignore rules and text conversion settings. Only untracked text files up to 128 KiB are eligible.".into();
                        None
                    }
                    _ => { view.status="This path or its checkout could not be verified. Refresh worktrees and review it again.".into(); None },
                };
                if let Some(compare)=view.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()) { compare.result=result; }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
    // Only a visible action from the same inspection and filter may use a row.
    // Its captured Arc still supplies the exact reviewed checkout to the existing
    // validation path. No branch or path is ever reconstructed from the query.
    fn current_checkout_page(&self, generation: &Arc<()>) -> bool {
        self.navigation.git_open && self.selected == self.saved.sidebar.active
            && self.navigation.git_review.is_none()
            && self.navigation.restore_review.is_none()
            && self.navigation.archive_review.is_none()
            && self.navigation.worktree_picker.as_ref().is_some_and(|picker| {
                self.selected.as_ref() == Some(&picker.owner)
                    && Arc::ptr_eq(&picker.generation, generation)
            })
    }

    fn worktree_rows<'a>(&'a self, mut area: Div, disabled: bool, cx: &mut Context<Self>)
        -> (Div, Vec<CheckoutRow<'a>>)
    {
        use gpui_kit::component::Selectable;
        let Some(picker) = self.navigation.worktree_picker.as_ref()
            .filter(|p| self.selected.as_ref() == Some(&p.owner)) else {return (area, vec![])};
        let disabled = disabled || self.navigation.reviewing_setup();
        let choices = &self.navigation.worktrees;
        let mut rows: Vec<_> = choices.iter().map(CheckoutRow::Choice).collect();
        rows.sort_by_key(|r| !matches!(r, CheckoutRow::Choice(c) if c.selected_checkout()));
        rows.extend(self.navigation.checkout_notices.iter().map(|s| CheckoutRow::Blocked(s.as_str())));
        let total = rows.len();
        if !self.workspace_read_pending() {
            let head = picker.source_head.as_deref().unwrap_or("branch and commit unknown");
            area = area.child(format!("Current folder at last check · {head}"));
        }
        if total == 0 {return (area, vec![]);}
        area = area.child("Status and listed chat counts reflect the last check. Counts include archived chats. Tracked status checks raw file bytes. Staged status compares the index with the verified HEAD tree using supported local loose or packed objects. Untracked counts include eligible files with verified local ignore decisions. Unsupported formats, ignore rules and scan limits can leave status unknown; filters are not applied to tracked bytes.");
        if let Some(current) = choices.iter().find(|c| c.selected_checkout() && !c.incomplete() && !c.recovery_only()) {
            area = area.child(format!("Selected checkout · {} · {}", current.branch(), current.path()));
        }
        let blocked = self.navigation.checkout_notices.len();
        if blocked > 0 {
            area = area.child(format!("{blocked} unavailable at last check. See Needs attention for details."));
        }
        let raw_query = picker.query.read(cx).value();
        let query = checkout_query(&raw_query);
        area = area.child(Input::new(&picker.query)
            .aria_label("Filter managed worktrees by branch, folder, base or commit").disabled(disabled));
        rows.retain(|r| r.matches(&query));
        let mut filters = div().flex().flex_wrap().gap_1();
        for (id, filter, label) in [
            ("all", CheckoutFilter::All, "All"),
            ("ready", CheckoutFilter::Ready, "Ready"),
            ("archived", CheckoutFilter::Archived, "Archived"),
            ("attention", CheckoutFilter::Attention, "Needs attention"),
        ] {
            let n = rows.iter().filter(|r| filter == CheckoutFilter::All || r.status() == filter).count();
            let generation = picker.generation.clone();
            filters = filters.child(Button::new(format!("ordinary.saved.worktrees.filter.{id}"))
                .label(format!("{label} ({n})")).selected(picker.filter == filter)
                .on_activate(disabled, cx.listener(move |v, _, _, cx| {
                    if !v.current_checkout_page(&generation) {return;}
                    if let Some(state) = &mut v.navigation.worktree_picker {
                        state.filter = filter;
                        state.reset_page();
                        cx.notify();
                    }
                })));
        }
        if checkout_can_clear(&raw_query, picker.filter) {
            let generation = picker.generation.clone();
            filters = filters.child(Button::new("ordinary.saved.worktrees.filter.clear")
                .label("Clear filters").on_activate(disabled, cx.listener(move |v, _, w, cx| {
                    if !v.current_checkout_page(&generation) {return;}
                    if let Some(state) = &mut v.navigation.worktree_picker {
                        state.filter = CheckoutFilter::All;
                        state.reset_page();
                        state.query.update(cx, |input, cx| input.set_value("", w, cx));
                        state.query.read(cx).focus_handle(cx).focus(w, cx);
                        cx.notify();
                    }
                })));
        }
        area = area.child(filters);
        rows.retain(|r| picker.filter == CheckoutFilter::All || r.status() == picker.filter);
        if rows.is_empty() {
            let message = "No worktrees match these filters. Use Clear filters to return to the full list.";
            return (area.child(div().id("ordinary.saved.worktrees.empty")
                .role(Role::Status).aria_label(message).child(message)), rows);
        }
        let range = checkout_range(picker.page, rows.len());
        let page = range.start / WORKTREE_PAGE_SIZE;
        let pages = rows.len().div_ceil(WORKTREE_PAGE_SIZE);
        let summary = format!("{} of {total} worktrees · Page {} of {pages}", rows.len(), page + 1);
        area = area.child(div().id("ordinary.saved.worktrees.count")
            .role(Role::Status).aria_label(summary.clone()).child(summary));
        if pages > 1 {
            let mut nav = div().flex().flex_wrap().gap_1();
            for (id, label, target) in [
                ("prev", "Previous worktrees", page.saturating_sub(1)),
                ("next", "Next worktrees", page + 1),
            ] {
                let generation = picker.generation.clone();
                nav = nav.child(Button::new(format!("ordinary.saved.worktrees.page.{id}"))
                    .label(label).on_activate(disabled || target == page || target >= pages,
                        cx.listener(move |v, _, _, cx| {
                            if !v.current_checkout_page(&generation) {return;}
                            if let Some(state) = &mut v.navigation.worktree_picker {
                                state.page = target;
                                state.conflict_selection = None;
                                state.conflict_pages = None;
                                state.generation = Arc::new(());
                                cx.notify();
                            }
                        })));
            }
            area = area.child(nav);
        }
        (area, rows.into_iter().skip(range.start).take(WORKTREE_PAGE_SIZE).collect())
    }
}

#[cfg(test)]
mod worktree_picker_tests {
    use super::{archive_lock_feedback, checkout_matches, checkout_query, checkout_range, conflict_stage_summary};

    #[::core::prelude::v1::test]
    fn worktree_inspection_time_is_explicit_and_unknown_is_not_current() {
        assert_eq!(super::inspection_time(Some(std::time::UNIX_EPOCH)),
            "Inspection completed 1970-01-01 00:00:00 UTC");
        assert_eq!(super::inspection_time(None), "Inspection time unavailable");
    }

    #[::core::prelude::v1::test]
    fn conflict_stage_labels_distinguish_missing_sides() {
        assert_eq!(conflict_stage_summary(0b1010), "Base (stage 1): present · Ours (stage 2): missing · Theirs (stage 3): present");
    }

    #[::core::prelude::v1::test]
    fn worktree_picker_archive_lock_feedback_distinguishes_unknown_from_locked() {
        let (blocked, reason) = archive_lock_feedback(Some(true));
        assert!(blocked);
        assert!(reason.unwrap().contains("Refresh checkout branches"));
        let (blocked, reason) = archive_lock_feedback(None);
        assert!(!blocked);
        assert!(reason.unwrap().contains("unknown"));
        assert_eq!(archive_lock_feedback(Some(false)), (false, None));
    }

    #[::core::prelude::v1::test]
    fn worktree_picker_can_clear_whitespace_and_status_filters() {
        use super::{checkout_can_clear, CheckoutFilter};
        assert!(!checkout_can_clear("", CheckoutFilter::All));
        assert!(checkout_can_clear("  ", CheckoutFilter::All));
        assert!(checkout_can_clear("", CheckoutFilter::Attention));
        assert!(checkout_can_clear("missing", CheckoutFilter::All));
    }

    #[::core::prelude::v1::test]
    fn worktree_picker_matches_without_rewriting_bound_paths() {
        let fields = ["Feature/UI", r"C:\Worktrees\Repo-A", "main", "abcdef01234"];
        for search in [" feature\\UI ", "/repo-a", "MAIN", "CDEF01", ""] {
            assert!(checkout_matches(&checkout_query(search), &fields));
        }
        assert!(!checkout_matches("repo-b", &fields));
        assert!(!checkout_matches("mainabc", &fields));
    }

    #[::core::prelude::v1::test]
    fn worktree_picker_clamps_after_inventory_shrinks() {
        assert_eq!(checkout_range(2, 0), 0..0);
        assert_eq!(checkout_range(1, 8), 0..8);
        assert_eq!(checkout_range(1, 9), 8..9);
        assert_eq!(checkout_range(usize::MAX, 100), 96..100);
    }
}
