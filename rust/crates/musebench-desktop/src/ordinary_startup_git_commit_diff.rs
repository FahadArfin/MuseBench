struct CommitFields {
    history: Option<Arc<musebench_platform::ordinary_profile::GitHistoryPage>>,
    changed: Option<Arc<Vec<String>>>,
    changed_page: usize,
    changed_filter: Entity<InputState>,
    _filter_subscription: Subscription,
    base: Entity<InputState>,
    tip: Entity<InputState>,
    _subscriptions: [Subscription; 2],
}

fn valid_commit_id(id: &str) -> bool {
    id.len() == 40
        && id.bytes().any(|b| b != b'0')
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl CommitFields {
    fn new(
        choice: &SavedWorktreeChoice,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Self {
        let mut field = |initial: &str, hint: &'static str| {
            let value = if valid_commit_id(initial) {
                initial.to_owned()
            } else {
                String::new()
            };
            let input = cx.new(|cx| {
                InputState::new(window, cx)
                    .placeholder(hint)
                    .default_value(value)
                    .validate(|s, _| s.len() <= 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            });
            let watch = cx.subscribe_in(&input, window, |view, input, event, _, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let Some(compare) = view
                    .navigation
                    .worktree_picker
                    .as_mut()
                    .and_then(|picker| picker.comparison.as_mut())
                else {
                    return;
                };
                if compare.revisions.as_ref().is_some_and(|r| {
                    r.base.entity_id() == input.entity_id()
                        || r.tip.entity_id() == input.entity_id()
                }) {
                    compare.result = None;
                    if let Some(fields) = compare.revisions.as_mut() { fields.changed = None; fields.changed_page = 0; }
                    compare.request = Arc::new(());
                    cx.notify();
                }
            });
            (input, watch)
        };
        let (base, first) = field(choice.base(), "Earlier commit ID");
        let (tip, second) = field(choice.commit(), "Later commit ID");
        let changed_filter = cx.new(|cx| InputState::new(window, cx)
            .placeholder("Filter changed paths")
            .validate(|s, _| s.len() <= 1024 && !s.chars().any(char::is_control)));
        let filter_subscription = cx.subscribe_in(&changed_filter, window, |view, input, event, _, cx| {
            if !matches!(event, InputEvent::Change) { return; }
            if let Some(fields) = view.navigation.worktree_picker.as_mut().and_then(|p|p.comparison.as_mut()).and_then(|c|c.revisions.as_mut()) {
                if fields.changed_filter.entity_id() == input.entity_id() { fields.changed_page = 0; cx.notify(); }
            }
        });
        Self {
            changed_filter,
            _filter_subscription: filter_subscription,
            base,
            tip,
            history: None,
            changed: None,
            changed_page: 0,
            _subscriptions: [first, second],
        }
    }

    fn ids(&self, cx: &App) -> Option<(String, String)> {
        let base = self.base.read(cx).value().to_ascii_lowercase();
        let tip = self.tip.read(cx).value().to_ascii_lowercase();
        (valid_commit_id(&base) && valid_commit_id(&tip) && base != tip).then_some((base, tip))
    }
}

// Render one verified base-to-tip comparison. Each navigation request is
// independently reread by the caller; a changed source resets the page.
fn git_commit_diff(
    result: musebench_platform::ordinary_profile::GitCommitComparison,
    jump: GitJump,
    previous: Option<String>,
) -> GitCompareResult {
    use musebench_platform::ordinary_profile::OrdinarySavedReports;
    use sha2::{Digest, Sha256};
    let fingerprint = format!(
        "{:x}",
        Sha256::digest(
            serde_json::to_vec(&(
                &result.path,
                &result.base,
                &result.tip,
                &result.before,
                &result.after,
                result.before_mode,
                result.after_mode,
                result.before_nontext,
                result.after_nontext,
            ))
            .unwrap_or_default()
        )
    );
    let changed = previous.as_ref().is_some_and(|old| old != &fingerprint);
    let before = result.before.as_deref().unwrap_or("");
    let after = result.after.as_deref().unwrap_or("");
    let mut starts = Vec::new();
    let (_, pages, counts) =
        OrdinarySavedReports::diff_page_with_hunks(before, after, 0, false, &mut starts);
    let pages = pages.max(1);
    if result.before_nontext || result.after_nontext {
        starts.clear();
    }
    let hunks: Vec<_> = starts
        .into_iter()
        .map(|(page, row)| (page, row, "commit"))
        .collect();
    let (page, selected) = git_jump(if changed { GitJump::First } else { jump }, &hunks, pages);
    let mut scratch = Vec::new();
    let (body, _, _) =
        OrdinarySavedReports::diff_page_with_hunks(before, after, page, false, &mut scratch);
    let body = if result.before_nontext || result.after_nontext {
        body
    } else {
        git_empty_presence_body(result.before.as_deref(), result.after.as_deref(), body)
    };
    let status = git_change_label(
        result.before.as_deref(),
        result.after.as_deref(),
        result.before_nontext,
        result.after_nontext,
        result.before_mode != result.after_mode,
    );
    let text = format!(
        "{}From {} · {}\nTo {} · {}\nCommit comparison ({} pages) · {} · {} · {}\n{}",
        if changed {
            "Comparison changed; reset to the first page.\n"
        } else {
            ""
        },
        result.base,
        git_side_label(result.before.as_deref(), result.before_nontext),
        result.tip,
        git_side_label(result.after.as_deref(), result.after_nontext),
        pages,
        status,
        git_pair_label(result.before_nontext, result.after_nontext, counts),
        git_mode_label(result.before_mode, result.after_mode),
        body
    );
    GitCompareResult {
        new_file: false,
        stage_token: None,
        stage_delete: false,
        show_stage_preview: false,
        unstage_token: None,
        unstage_preview: false,
        show_unstage_preview: false,
        path: result.path,
        text: zeroize::Zeroizing::new(text),
        page,
        pages,
        fingerprint,
        hunks,
        selected,
        commits: Some((result.base, result.tip)),
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn git_commit_diff_binds_revision_and_distinguishes_unavailable_sides() {
    use musebench_platform::ordinary_profile::GitCommitComparison;
    let result = |before: Option<&str>,
                  after: Option<&str>,
                  before_nontext: bool,
                  after_nontext: bool| GitCommitComparison {
        path: "source.txt".into(),
        base: "a".repeat(40),
        tip: "b".repeat(40),
        before: before.map(str::to_owned),
        after: after.map(str::to_owned),
        before_mode: before.map(|_| 0o100644),
        after_mode: after.map(|_| 0o100755),
        before_nontext,
        after_nontext,
    };
    let added = git_commit_diff(result(None, Some(""), false, false), GitJump::First, None);
    assert!(added.text.contains("file presence differs"));
    assert!(added.text.contains("Mode added"));
    assert_eq!(added.commits.as_ref().unwrap().0, "a".repeat(40));
    let binary = git_commit_diff(
        result(None, Some("visible"), true, false),
        GitJump::First,
        None,
    );
    assert!(binary.text.contains("not as changes"));
    assert!(binary.hunks.is_empty());
    let changed = git_commit_diff(
        result(Some("old\n"), Some("new\n"), false, false),
        GitJump::Page(999),
        Some(added.fingerprint.clone()),
    );
    assert!(changed.text.contains("reset to the first page"));
    assert_eq!(changed.page, 0);
    assert!(changed.text.contains("Mode changed"));
    assert_ne!(added.fingerprint, changed.fingerprint);
}
