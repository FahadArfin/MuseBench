//! Inspect a complete saved bundle without opening its files in a browser.
use super::*;
use std::collections::BTreeSet;
#[path="ordinary_sites_selection.rs"] mod selection;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FileChange {
    path: String,
    draft_bytes: Option<usize>,
    version_bytes: Option<usize>,
    draft_sha256: Option<String>,
    version_sha256: Option<String>,
    same: bool,
    readable: bool,
    #[serde(default)]
    comparable: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Diff {
    review: String,
    file: String,
    summary: String,
    pages: Vec<String>,
    #[serde(skip)]
    page: usize,
}

#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct FileRestore {
    path: Option<String>,
    indices: Option<Vec<usize>>,
    removals: Option<Vec<usize>>,
    result_hash: String,
    version_hash: String,
    review: String,
    open: String,
}

impl FileRestore {
    pub(super) fn selected(&self) -> bool { self.indices.is_some() }

    pub(super) fn accepts(&self, result: &Open, version_hash: &str) -> bool {
        result.restored.as_ref() == Some(self) && self.version_hash == version_hash
            && self.result_hash == result.item.draft_hash
            && result.file.as_deref() == Some(self.open.as_str())
    }
}

impl FileChange {
    fn action(&self) -> &'static str {
        match (self.draft_bytes, self.version_bytes) {
            (None, Some(_)) => "Add",
            (Some(_), None) => "Remove",
            _ if self.same => "Keep",
            _ => "Replace",
        }
    }
}

// Explain which side retains the file, using only the validated comparison metadata.
fn missing_file_detail(row: &FileChange) -> Option<String> {
    match (row.draft_bytes, row.version_bytes) {
        (None, Some(bytes)) => Some(format!("Absent from the current draft; retained in this saved version ({bytes} bytes, SHA-256 {}).{}",
            row.version_sha256.as_deref().unwrap_or("unavailable"),
            if row.readable { " Use Read from version to inspect its saved text." } else { " Saved text is not available to read here." })),
        (Some(bytes), None) => Some(format!("Present in the current draft ({bytes} bytes, SHA-256 {}); absent from this saved version. Restoring this change would remove it.",
            row.draft_sha256.as_deref().unwrap_or("unavailable"))),
        _ => None,
    }
}

// Counts cover the complete comparison, independent of the current page.
fn comparison_filter_label(files: &[FileChange], changes_only: bool) -> String {
    if changes_only {
        format!("Show all files ({})", files.len())
    } else {
        format!("Show changes only ({})", files.iter().filter(|row| !row.same).count())
    }
}

#[cfg(test)]
mod filter_label_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn counts_all_rows_independent_of_page() {
        let row = |same| FileChange { path: String::new(), draft_bytes: Some(1),
            version_bytes: Some(1), draft_sha256: None, version_sha256: None,
            same, readable: false, comparable: false };
        let files = vec![row(true), row(false), row(false)];
        assert_eq!(comparison_filter_label(&files, false), "Show changes only (2)");
        assert_eq!(comparison_filter_label(&files, true), "Show all files (3)");
        assert_eq!(comparison_filter_label(&[], false), "Show changes only (0)");
    }
    #[::core::prelude::v1::test]
    fn kinds_and_paths_intersect() {
        let row = |path: &str, draft_bytes, version_bytes, same| FileChange {
            path: path.into(), draft_bytes, version_bytes, same, draft_sha256: None,
            version_sha256: None, readable: false, comparable: false };
        let rows = [row("assets/a", None, Some(1), false), row("assets/b", Some(1), None, false),
            row("index.html", Some(1), Some(2), false), row("assets/c", Some(1), Some(1), true)];
        let count = |kind| rows.iter().filter(|r| kind_matches(r, kind) && path_matches(&r.path, "assets/")).count();
        assert_eq!((count(0), count(1), count(2), count(3)), (3, 1, 1, 0));
        assert!(kind_matches(&rows[2], 3));
        assert!(!kind_matches(&rows[3], 3));
        assert!(!kind_matches(&rows[0], 4));
    }
    #[::core::prelude::v1::test]
    fn copied_list_is_complete_bounded_and_contains_no_contents() {
        let row = FileChange { path: "assets/a.css".into(), draft_bytes: None, version_bytes: Some(12),
            draft_sha256: None, version_sha256: None, same: false, readable: true, comparable: true };
        let (count, text) = change_list([&row].into_iter(), 1024).unwrap();
        assert_eq!(count, 1);
        assert_eq!(text, "Filtered changes: 1\nAdd \"assets/a.css\"\n");
        assert!(change_list([&row].into_iter(), text.len() - 1).is_none());
        assert_eq!(change_list(std::iter::empty(), 1024).unwrap().0, 0);
    }
    #[::core::prelude::v1::test]
    fn missing_side_describes_retained_metadata() {
        let mut row = FileChange { path: "a.txt".into(), draft_bytes: None, version_bytes: Some(4),
            draft_sha256: None, version_sha256: Some("abc".into()), same: false, readable: true, comparable: true };
        let detail = missing_file_detail(&row).unwrap();
        assert!(detail.contains("retained in this saved version"));
        assert!(detail.contains("SHA-256 abc"));
        assert!(detail.contains("Read from version"));
        row.draft_bytes = Some(4); row.version_bytes = None;
        row.draft_sha256 = Some("def".into()); row.version_sha256 = None;
        assert!(missing_file_detail(&row).unwrap().contains("Restoring this change would remove it"));
    }
    #[::core::prelude::v1::test]
    fn path_substrings_are_case_insensitive() {
        assert!(path_matches("assets/Logo.PNG", "LOGO"));
        assert!(path_matches("index.html", ""));
        assert!(!path_matches("index.html", "assets/"));
    }

}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Comparison {
    owner: SourceOwner,
    version_id: String,
    version_hash: String,
    number: u64,
    backup: bool,
    files: Vec<FileChange>,
    review: String,
    #[serde(skip)]
    offset: usize,
    #[serde(skip)]
    changes_only: bool,
    #[serde(skip)]
    path_filter: String,
    #[serde(skip)]
    kind_filter: u8,
    #[serde(skip)]
    confirming: bool,
    #[serde(skip)]
    confirm_file: Option<String>,
    #[serde(skip)]
    selected: BTreeSet<usize>,
    #[serde(skip)]
    confirm_selected: Option<usize>,
    #[serde(skip)]
    diff: Option<Diff>,
    #[serde(skip)]
    change_focus: Option<usize>,
}

impl Comparison {
    pub(super) fn cancel_restore(&mut self) {
        self.confirming = false;
        self.confirm_file = None;
        self.confirm_selected = None;
    }
    pub(super) fn clear_diff(&mut self) { self.diff = None; self.change_focus = None; }

    fn focus_change(&mut self, index: usize) {
        // Changes-only paging keeps original manifest indices. Count only
        // the rows actually displayed before the requested changed file.
        let position = self.files[..index].iter().filter(|row| (!self.changes_only || !row.same) && kind_matches(row, self.kind_filter) && path_matches(&row.path, &self.path_filter)).count();
        self.offset = position / SOURCE_PAGE * SOURCE_PAGE;
        self.change_focus = Some(index);
    }

    pub(super) fn accept_diff(&mut self, owner: Option<&SourceOwner>, review: &str, file: &str, value: Value) -> bool {
        if owner != Some(&self.owner) || self.review != review
            || !self.change_focus.and_then(|index| self.files.get(index))
                .is_some_and(|row| row.path == file && row.comparable) {
            return false;
        }
        self.diff = serde_json::from_value::<Diff>(value).ok().filter(|data|
            data.review == review && data.file == file && data.summary.len() <= 512
            && (1..=6000).contains(&data.pages.len())
            && data.pages.iter().all(|page|!page.is_empty() && page.len()<=32*1024));
        self.diff.is_some()
    }

    pub(super) fn matches(&self, site: &SitesUi, owner: &SourceOwner, version: &Version) -> bool {
        let Some((revision, rows)) = &site.versions else { return false; };
        revision == &owner.revision && self.matches_history(site, owner, version, rows)
    }

    fn matches_history(&self, site: &SitesUi, owner: &SourceOwner, version: &Version, rows: &[Version]) -> bool {
        if !site.local_editor || &self.owner != owner
            || site.source_owner().as_ref() != Some(owner)
            || self.version_id != version.id || self.version_hash != version.hash
            || self.number != version.number || !valid_hash(&self.review)
            || self.files.is_empty() || self.files.len() > 2 * SOURCE_FILES {
            return false;
        }
        if !rows.contains(version)
            || self.backup != !rows.iter().any(|row| row.hash == owner.draft_hash) {
            return false;
        }
        let mut counts = [0usize; 2];
        let mut totals = [0usize; 2];
        for row in &self.files {
            if !valid_source_path(&row.path)
                || (row.draft_bytes.is_none() && row.version_bytes.is_none())
                || row.draft_bytes.is_some() != row.draft_sha256.is_some()
                || row.version_bytes.is_some() != row.version_sha256.is_some()
                || row.draft_sha256.iter().chain(&row.version_sha256).any(|hash| !valid_hash(hash))
                || row.same != (row.draft_sha256 == row.version_sha256)
                || (row.readable && row.version_bytes.is_none())
                || (row.comparable && (row.same || row.version_bytes.is_some() && !row.readable))
                || (row.same && row.draft_bytes != row.version_bytes) {
                return false;
            }
            for (side, bytes) in [row.draft_bytes, row.version_bytes].into_iter().enumerate() {
                if let Some(bytes) = bytes {
                    if bytes > file_buffers::FILE_BYTES { return false; }
                    counts[side] += 1;
                    totals[side] += bytes;
                }
            }
        }
        counts.into_iter().all(|n| (1..=SOURCE_FILES).contains(&n))
            && totals.into_iter().all(|bytes|bytes <= 25 * 1024 * 1024)
            && self.files.windows(2).all(|pair| pair[0].path.encode_utf16().cmp(pair[1].path.encode_utf16()).is_lt())
            && self.files.iter().any(|row| row.path == "index.html" && row.readable && row.draft_bytes.is_some())
            && (self.version_hash == owner.draft_hash) == self.files.iter().all(|row|row.same)
            && self.manifest(|_| false).is_ok_and(|m| m.hash == owner.draft_hash)
            && self.manifest(|_| true).is_ok_and(|m| m.hash == self.version_hash)
    }
}

fn kind_matches(row: &FileChange, kind: u8) -> bool {
    match kind { 0 => true, 1 => row.action() == "Add", 2 => row.action() == "Remove",
        3 => row.action() == "Replace", _ => false }
}

const CHANGE_LIST_LIMIT: usize = 64 * 1024;

// Include metadata only. Reject overflow instead of silently copying a partial list.
fn change_list<'a>(rows: impl Iterator<Item = &'a FileChange>, limit: usize) -> Option<(usize, String)> {
    let mut lines = String::new();
    let mut count = 0usize;
    for row in rows.filter(|row| !row.same) {
        let line = format!("{} {:?}\n", row.action(), row.path);
        if lines.len().checked_add(line.len())? > limit { return None; }
        lines.push_str(&line);
        count += 1;
    }
    let header = format!("Filtered changes: {count}\n");
    if header.len().checked_add(lines.len())? > limit { return None; }
    Some((count, header + &lines))
}

fn path_matches(path: &str, query: &str) -> bool {
    path.to_lowercase().contains(&query.to_lowercase())
}

fn open_change<T: SitesScreen>(view: &mut T, review: &str, expected_focus: Option<usize>, index: usize, expected_filter: &str, expected_scope: bool, expected_kind: u8, expected_offset: usize,
    window: &mut Window, cx: &mut Context<T>) {
    if view.site_actions_blocked() || view.preview_active() { return; }
    let site = view.site_state_mut();
    if site.busy() || site.unknown || site.composing(window, cx) { return; }
    let owner = site.source_owner();
    let Some(current) = site.comparison.as_mut().filter(|c| c.review == review
        && owner.as_ref() == Some(&c.owner) && c.change_focus == expected_focus
        && c.confirm_selected.is_none() && c.path_filter == expected_filter
        && c.changes_only == expected_scope && c.kind_filter == expected_kind && c.offset == expected_offset) else { return; };
    let Some(row) = current.files.get(index).filter(|row| !row.same && kind_matches(row, current.kind_filter) && path_matches(&row.path, &current.path_filter)) else { return; };
    let file = row.path.clone();
    let comparable = row.comparable;
    current.cancel_restore();
    current.clear_diff();
    current.focus_change(index);
    if comparable {
        let request = json!({"operation":"versionDiff","id":current.owner.id,"draftHash":current.owner.draft_hash,
            "revision":current.owner.revision,"versionId":current.version_id,"versionHash":current.version_hash,
            "review":review,"file":file});
        view.start_site(request, Purpose::VersionDiff { review: review.to_owned(), file });
    }
    cx.notify();
}

fn change_navigation<T: SitesScreen>(review: &Comparison, index: usize, busy: bool, cx: &mut Context<T>) -> Div {
    let changed: Vec<_> = review.files.iter().enumerate().filter(|(_, row)| !row.same && kind_matches(row, review.kind_filter) && path_matches(&row.path, &review.path_filter)).map(|(i, _)| i).collect();
    let Some(position) = changed.iter().position(|&i| i == index) else { return div(); };
    let row = &review.files[index];
    let mut nav = div().flex().flex_wrap().gap_1()
        .child(format!("Changed file {} of {} · {}", position + 1, changed.len(), row.action()));
    for (id, label, target) in [
        ("ordinary.sites.diff.previous-file", "Previous changed file", position.checked_sub(1)),
        ("ordinary.sites.diff.next-file", "Next changed file", (position + 1 < changed.len()).then_some(position + 1)),
    ] {
        let target = target.and_then(|i| changed.get(i)).copied();
        let key = review.review.clone();
        let filter = review.path_filter.clone();
        let scope = review.changes_only;
        let kind = review.kind_filter;
        let offset = review.offset;
        nav = nav.child(Button::new(id).label(label).on_activate(busy || target.is_none(),
            cx.listener(move |view, _, window, cx| {
                if let Some(next) = target { open_change(view, &key, Some(index), next, &filter, scope, kind, offset, window, cx); }
            })));
    }
    nav
}

// The launch planner uses the same validated comparison as version restore.
// Only file metadata crosses into this view. No file is interpreted as markup.
pub(crate) struct LaunchManifest {
    pub(crate) version: Version,
    pub(crate) summary: String,
    pub(crate) lines: Vec<String>,
    pub(crate) page: usize,
}
impl LaunchManifest {
    pub(crate) fn read(
        site: &SitesUi, version: Version, history: &[Version], value: Value,
    ) -> Option<Self> {
        let owner = site.source_owner()?;
        let review = serde_json::from_value::<Comparison>(value).ok()?;
        if !review.matches_history(site, &owner, &version, history) { return None; }
        let mut lines = Vec::new();
        let (mut count, mut bytes, mut different) = (0u64, 0u64, 0usize);
        for file in review.files {
            let path = visible_source_path(&file.path);
            if !file.same { different += 1; }
            let Some(size) = file.version_bytes else {
                lines.push(format!("{path} · only in draft · excluded"));
                continue;
            };
            count += 1;
            bytes += size as u64;
            let state = if file.same { "unchanged" } else if file.draft_bytes.is_some() {
                "differs from draft"
            } else { "only in version" };
            lines.push(format!("{path} · {size} bytes · {state}"));
        }
        if version.file_count.is_some_and(|n| n != count) || version.bytes.is_some_and(|n| n != bytes) {
            return None;
        }
        let changed = match different {
            0 => "matches the saved draft".to_owned(),
            1 => "one file differs from the saved draft".to_owned(),
            n => format!("{n} files differ from the saved draft"),
        };
        let summary = format!("Version {} · {count} files · {bytes} bytes · {changed}", version.number);
        Some(Self { version, summary, lines, page: 0 })
    }
}

pub(super) fn version_controls<T: SitesScreen>(
    this: &T, mut panel: Stateful<Div>, index: usize, version: &Version, blocked: bool,
    cx: &mut Context<T>,
) -> Stateful<Div> {
    let Some(owner) = this.site_state().source_owner() else { return panel; };
    let version = version.clone();
    let label = if owner.draft_hash == version.hash {
        format!("Browse version {} · matches the saved draft", version.number)
    } else {
        format!("Compare version {} with saved draft", version.number)
    };
    panel = panel.child(Button::new(SharedString::from(format!("ordinary.sites.version.{index}.compare")))
        .label(label).on_activate(blocked, cx.listener(move |this, _, window, cx| {
            let site = this.site_state();
            if site.composing(window, cx) || site.source_owner().as_ref() != Some(&owner)
                || !site.versions.as_ref().is_some_and(|(rev, rows)| *rev == owner.revision && rows.contains(&version)) {
                return;
            }
            this.start_site(json!({"operation":"compareVersion","revision":owner.revision,
                "id":owner.id,"draftHash":owner.draft_hash,"versionId":version.id,"versionHash":version.hash}),
                Purpose::CompareVersion { owner:owner.clone(), version:version.clone() });
            cx.notify();
        })));
    panel
}

pub(super) fn panel<T: SitesScreen>(
    this: &T, mut panel: Stateful<Div>, review: &Comparison, busy: bool, cx: &mut Context<T>,
) -> Stateful<Div> {
    let site = this.site_state();
    if !site.local_editor || site.source_owner().as_ref() != Some(&review.owner) {
        return panel;
    }
    let number = review.number;
    let full = review.backup && site.versions.as_ref().is_none_or(|(_, rows)| rows.len() >= 30);
    let dirty = site.selected_dirty(cx);
    let blocked = busy || dirty || full || this.preview_active();
    let notice = if dirty {
        "Save or discard your edits before restoring the local draft."
    } else if full {
        "All 30 version slots are full. The current draft needs a saved copy before it can be replaced."
    } else if review.backup {
        "The current draft will be saved as a new version before its files are replaced. The published site will stay unchanged."
    } else {
        "The current draft already has a saved version. Only local files will change."
    };
    if let Some(offset) = review.confirm_selected {
        return selection::review(panel, review, offset, notice, busy, blocked, cx);
    }
    let count = |name: &str|review.files.iter().filter(|row|row.action()==name).count();
    let heading = format!("Restoring version {number} would add {}, replace {}, remove {} and keep {} files.",
        count("Add"),count("Replace"),count("Remove"),count("Keep"));
    panel = panel.child(div().id("ordinary.sites.comparison.summary")
        .role(Role::Heading).aria_label(heading.clone()).child(heading));
    let changed = review.version_hash != review.owner.draft_hash;
    if changed {
        let key = review.review.clone();
        let filter = review.changes_only;
        let kind = review.kind_filter;
        let path = review.path_filter.clone();
        let offset = review.offset;
        let label = comparison_filter_label(&review.files, filter);
        panel = panel.child(Button::new("ordinary.sites.comparison.filter")
            .label(label)
            .on_activate(busy, cx.listener(move |this,_,window,cx| {
                let site = this.site_state_mut();
                if site.busy() || site.composing(window,cx) { return; }
                let owner = site.source_owner();
                if let Some(c) = site.comparison.as_mut().filter(|c| c.review == key && c.changes_only == filter && c.kind_filter == kind
                    && c.path_filter == path && c.offset == offset && owner.as_ref() == Some(&c.owner)) {
                    c.changes_only = !c.changes_only;
                    c.path_filter.clear();
                    c.kind_filter = 0;
                    site.comparison_filter.update(cx, |field,cx| field.set_value("",window,cx));
                    c.offset = 0;
                    c.cancel_restore();
                    c.clear_diff();
                    cx.notify();
                }
            })));
    }
    let key = review.review.clone();
    let previous = review.path_filter.clone();
    let scope = review.changes_only;
    let kind = review.kind_filter;
    let offset = review.offset;
    panel = panel.child(Input::new(&site.comparison_filter).aria_label("Filter comparison by file path").disabled(busy))
        .child(Button::new("ordinary.sites.comparison.search").label("Filter paths")
            .on_activate(busy, cx.listener(move |this,_,window,cx| {
                let site = this.site_state_mut();
                if site.busy() || site.composing(window,cx) { return; }
                let owner = site.source_owner();
                let query = site.comparison_filter.read(cx).value().to_string();
                if let Some(c) = site.comparison.as_mut().filter(|c| c.review == key
                    && c.path_filter == previous && c.changes_only == scope && c.kind_filter == kind && c.offset == offset && owner.as_ref() == Some(&c.owner)) {
                    c.path_filter = query;
                    c.offset = 0;
                    c.cancel_restore();
                    c.clear_diff();
                    cx.notify();
                }
            })));
    // Counts reflect the path and all/changes scope, before selecting a kind.
    for (id, label, kind) in [
        ("ordinary.sites.comparison.kind.all", "All kinds", 0),
        ("ordinary.sites.comparison.kind.added", "Added", 1),
        ("ordinary.sites.comparison.kind.removed", "Removed", 2),
        ("ordinary.sites.comparison.kind.modified", "Modified", 3),
    ] {
        let count = review.files.iter().filter(|row| (!review.changes_only || !row.same)
            && path_matches(&row.path, &review.path_filter) && kind_matches(row, kind)).count();
        let key = review.review.clone();
        let previous = review.kind_filter;
        let path = review.path_filter.clone();
        let scope = review.changes_only;
        let offset = review.offset;
        let title = format!("{} {} ({count})", if kind == previous { "Selected:" } else { "Show" }, label);
        panel = panel.child(Button::new(id).label(title).on_activate(busy || kind == previous,
            cx.listener(move |this,_,window,cx| {
                let site = this.site_state_mut();
                if site.busy() || site.composing(window,cx) { return; }
                let owner = site.source_owner();
                if let Some(c) = site.comparison.as_mut().filter(|c| c.review == key
                    && c.kind_filter == previous && c.path_filter == path && c.changes_only == scope
                    && c.offset == offset && owner.as_ref() == Some(&c.owner)) {
                    c.kind_filter = kind;
                    c.offset = 0;
                    c.cancel_restore();
                    c.clear_diff();
                    cx.notify();
                }
            })));
    }
    let rows = review.files.iter().enumerate().filter(|(_,f)| (!review.changes_only || !f.same)
        && kind_matches(f, review.kind_filter) && path_matches(&f.path, &review.path_filter)).collect::<Vec<_>>();
    let copy_count = rows.iter().filter(|(_, row)| !row.same).count();
    let key = review.review.clone();
    let path = review.path_filter.clone();
    let scope = review.changes_only;
    let kind = review.kind_filter;
    let offset = review.offset;
    panel = panel.child(Button::new("ordinary.sites.comparison.copy-changes")
        .label(format!("Copy filtered changes ({copy_count})"))
        .on_activate(busy, cx.listener(move |this,_,window,cx| {
            let site = this.site_state_mut();
            if site.busy() || site.unknown || site.composing(window,cx) { return; }
            let owner = site.source_owner();
            let Some(c) = site.comparison.as_ref().filter(|c| c.review == key
                && c.path_filter == path && c.changes_only == scope && c.kind_filter == kind
                && c.offset == offset && c.confirm_selected.is_none()
                && owner.as_ref() == Some(&c.owner)) else { return; };
            let result = change_list(c.files.iter().filter(|row| (!scope || !row.same)
                && kind_matches(row, kind) && path_matches(&row.path, &path)), CHANGE_LIST_LIMIT);
            match result {
                Some((count, text)) => {
                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
                    site.message = format!("Copied {count} filtered changes.");
                }
                None => site.message = "The filtered change list exceeds 64 KiB; narrow the filters to copy it.".into(),
            }
            cx.notify();
        })));
    let end = (review.offset + SOURCE_PAGE).min(rows.len());
    let range = if rows.is_empty() { "No files to show".to_owned() } else {
        format!("Files {}–{} of {}", review.offset + 1, end, rows.len())
    };
    panel = panel.child(div().id("ordinary.sites.comparison.range")
        .role(Role::Label).aria_value(range.clone()).child(range));
    for &(index, row) in rows.iter().take(end).skip(review.offset) {
        let name = visible_source_path(&row.path);
        let size = |v: Option<usize>| v.map(|bytes| format!("{bytes} bytes")).unwrap_or_else(||"absent".into());
        let detail = format!("{} {name} · draft {} · version {}", row.action(),
            size(row.draft_bytes), size(row.version_bytes));
        panel = panel.child(div().id(SharedString::from(format!("ordinary.sites.comparison.{index}")))
            .role(Role::Label).aria_value(detail.clone()).child(detail));
        if let Some(detail) = missing_file_detail(row) {
            panel = panel.child(div().id(SharedString::from(format!("ordinary.sites.comparison.missing.{index}")))
                .role(Role::Label).aria_value(detail.clone()).child(detail));
        }
        if !row.same {
            let key = review.review.clone();
            let focus = review.change_focus;
            let filter = review.path_filter.clone();
            let scope = review.changes_only;
            let kind = review.kind_filter;
            let offset = review.offset;
            panel = panel.child(Button::new(SharedString::from(format!("ordinary.sites.comparison.diff.{index}")))
                .label(if row.comparable { format!("Show changes in {name}") } else { format!("Review file change for {name}") })
                .on_activate(busy,cx.listener(move |this,_,window,cx| {
                    open_change(this, &key, focus, index, &filter, scope, kind, offset, window, cx);
                })));
        }
        if review.change_focus == Some(index) {
            panel = panel.child(change_navigation(review,index,busy,cx));
            if let Some(diff) = review.diff.as_ref().filter(|d|d.file==row.path) {
                panel = panel.child(diff_view(diff,number,busy,cx));
            } else if !row.comparable {
                panel = panel.child("This file change is shown by its saved bundle metadata. A text diff is unavailable.");
            } else if !busy {
                panel = panel.child("Text changes could not be loaded. This file's reviewed metadata is still shown; open its text diff again to retry the read.");
            }
        }
        if row.readable {
            let file = row.path.clone();
            let key = review.review.clone();
            panel = panel.child(Button::new(SharedString::from(format!("ordinary.sites.comparison.read.{index}")))
                .label(if row.draft_bytes.is_none() { format!("Read from version {number}: {name} (absent from draft)") }
                    else { format!("Read {name} from version {number}") })
                .on_activate(busy, cx.listener(move |this, _, window, cx| {
                    let site = this.site_state();
                    if site.composing(window, cx) { return; }
                    let Some(c) = site.comparison.as_ref().filter(|c|c.review == key
                        && site.source_owner().as_ref() == Some(&c.owner)) else { return; };
                    let owner = &c.owner;
                    let request = json!({"operation":"versionFile","id":owner.id,"draftHash":owner.draft_hash,
                        "revision":owner.revision,"versionHash":c.version_hash,"versionId":c.version_id,
                        "file":file,"review":key});
                    let purpose = Purpose::VersionRead { id:owner.id.clone(),revision:owner.revision.clone(),
                        hash:owner.draft_hash.clone(),version_id:c.version_id.clone(),version_hash:c.version_hash.clone(),
                        file:file.clone(), number };
                    this.start_site(request, purpose);
                    cx.notify();
                })));
        }
        if !row.same {
            panel = panel.child(selection::toggle(review,index,row,blocked,cx));
            if review.selected.is_empty() && row.version_bytes.is_some() {
                panel = panel.child(restore_file(review,index,row,blocked,cx));
            }
        }
    }
    for (id, label, next, disabled) in [
        ("ordinary.sites.comparison.first","First comparison files",0,review.offset==0),
        ("ordinary.sites.comparison.previous","Previous comparison files",review.offset.saturating_sub(SOURCE_PAGE),review.offset==0),
        ("ordinary.sites.comparison.next","Next comparison files",end,end>=rows.len()),
        ("ordinary.sites.comparison.last","Last comparison files",rows.len().saturating_sub(1) / SOURCE_PAGE * SOURCE_PAGE,end>=rows.len()),
    ] {
        let key = review.review.clone();
        let filter = review.changes_only;
        let offset = review.offset;
        let path_filter = review.path_filter.clone();
        let kind = review.kind_filter;
        panel = panel.child(Button::new(id).label(label).on_activate(busy || disabled,
            cx.listener(move |this,_,_,cx| {
                let site = this.site_state_mut();
                if site.busy() { return; }
                let owner = site.source_owner();
                if let Some(c) = &mut site.comparison {
                    if c.review==key && c.changes_only==filter && c.path_filter == path_filter && c.kind_filter == kind && c.offset == offset && owner.as_ref() == Some(&c.owner) {
                        c.offset = next;
                        c.cancel_restore();
                        c.clear_diff();
                        cx.notify();
                    }
                }
            })));
    }
    if changed {
        panel = panel.child(div().id("ordinary.sites.comparison.notice")
            .role(Role::Label).aria_value(notice.to_owned()).child(notice));
        panel = selection::restore_options(panel, review, blocked, cx);
    }
    if !review.selected.is_empty() {
        panel = panel.child(selection::controls(review,busy,blocked,cx));
    }
    panel.child(Button::new("ordinary.sites.comparison.close")
        .label(if review.confirm_file.is_some() { "Cancel restore" } else { "Close file comparison" })
        .on_activate(busy, cx.listener(|this, _, _, cx| {
            let site = this.site_state_mut();
            if let Some(c) = site.comparison.as_mut().filter(|c|c.confirming || c.confirm_file.is_some()) {
                c.cancel_restore();
            } else {
                site.comparison = None;
            }
            cx.notify();
        })))
}

fn restore_file<T: SitesScreen>(review: &Comparison, index: usize, row: &FileChange, disabled: bool, cx: &mut Context<T>) -> Div {
    let mut area = div().flex().flex_col().gap_1();
    let key = review.review.clone();
    let file = row.path.clone();
    let confirming = review.confirm_file.as_ref() == Some(&file);
    let name = visible_source_path(&row.path);
    let label = if confirming {
        if let Err(reason) = review.manifest(|i| i == index) {
            return area.child(reason).child("Select related changes together or cancel this restore.");
        }
        let verb = if row.draft_bytes.is_some() { "Replace" } else { "Add" };
        area = area.child(format!("{verb} only {name} from version {}. The previous draft will stay in saved versions.",review.number));
        format!("Confirm restoring only {name}")
    } else {
        format!("Restore only {name}…")
    };
    let id = SharedString::from(format!("ordinary.sites.comparison.restore-file.{index}"));
    area.child(Button::new(id).label(label).on_activate(disabled,cx.listener(move |this,_,w,cx| {
        let site = this.site_state();
        if this.site_actions_blocked() || this.preview_active() || site.unknown || site.busy()
            || site.selected_dirty(cx) || site.composing(w,cx) { return; }
        let Some(c) = site.comparison.as_ref().filter(|c| c.review == key
            && site.source_owner().as_ref() == Some(&c.owner)
            && c.confirm_selected.is_none() && !c.confirming && c.selected.is_empty()
            && (c.confirm_file.as_ref() == Some(&file)) == confirming
            && c.files.get(index).is_some_and(|row|row.path == file && !row.same && row.version_bytes.is_some()))
        else { return; };
        if confirming {
            let Ok(result) = c.manifest(|i| i == index) else { return; };
            let target = FileRestore {
                path: Some(file.clone()), indices: None, removals: None,
                result_hash: result.hash, version_hash: c.version_hash.clone(),
                review: c.review.clone(),
                open: if c.files[index].readable { file.clone() } else { "index.html".into() },
            };
            let request = json!({"operation":"restoreFile","id":c.owner.id,"draftHash":c.owner.draft_hash,
                "revision":c.owner.revision,"versionId":c.version_id,"versionHash":c.version_hash,
                "file":target.path,"review":target.review,"resultHash":target.result_hash});
            let purpose = Purpose::RestoreDraft {
                owner:c.owner.clone(),hash:c.version_hash.clone(),part:Some(target),
            };
            this.start_site(request,purpose);
        } else if let Some(active) = &mut this.site_state_mut().comparison {
            active.confirming = false;
            active.confirm_file = Some(file.clone());
        }
        cx.notify();
    })))
}

fn diff_view<T: SitesScreen>(data: &Diff, number: u64, busy: bool, cx: &mut Context<T>) -> Div {
    let mut card = div().flex().flex_col().gap_1();
    let Some(page) = data.pages.get(data.page) else { return card; };
    let title = format!("{} · saved draft → version {number} · page {} of {}",
        visible_source_path(&data.file),data.page+1,data.pages.len());
    card = card.child(div().id("ordinary.sites.diff.heading")
        .role(Role::Heading).aria_label(title.clone()).child(title))
        .child(data.summary.clone())
        .child("− Draft     + Version");
    let mut body = div().id(SharedString::from(format!("ordinary.sites.diff.page.{}",data.page)))
        .role(Role::Group).aria_label("Read-only source changes")
        .max_h(px(360.)).overflow_y_scroll().font_family("Consolas");
    for (index,line) in page.split('\n').enumerate() {
        // Never interpret saved markup. Show directional overrides and the
        // otherwise invisible UTF-8 signature explicitly in review text.
        let text = visible_source_path(line).replace('\u{feff}',"⟨BOM⟩");
        let row = div().id(SharedString::from(format!("ordinary.sites.diff.line.{index}")))
            .role(Role::Label).aria_label(text.clone()).child(text);
        body = body.child(match line.as_bytes().first() {
            Some(b'+') => row.bg(rgba(0x22a76528)),
            _ if line.starts_with('−') => row.bg(rgba(0xe24c5528)),
            _ => row,
        });
    }
    let mut nav = div().flex().flex_wrap().gap_1();
    for (id,label,target) in [
        ("ordinary.sites.diff.previous","Previous changes",data.page.checked_sub(1)),
        ("ordinary.sites.diff.next","More changes",(data.page+1 < data.pages.len()).then_some(data.page+1)),
    ] {
        let Some(next) = target else { continue; };
        let review = data.review.clone();
        let file = data.file.clone();
        let current = data.page;
        nav = nav.child(Button::new(id).label(label).on_activate(busy,cx.listener(move |this,_,_,cx| {
            let site = this.site_state_mut();
            if site.busy() { return; }
            let owner = site.source_owner();
            if let Some(active) = site.comparison.as_mut().filter(|c| owner.as_ref() == Some(&c.owner)) {
                if let Some(diff) = active.diff.as_mut().filter(|d| d.review==review && d.file==file
                    && d.page==current && next<d.pages.len()) {
                    diff.page = next;
                    active.cancel_restore();
                    cx.notify();
                }
            }
        })));
    }
    let review = data.review.clone();
    let file = data.file.clone();
    let current = data.page;
    card.child(body).child(nav.child(Button::new("ordinary.sites.diff.close").label("Hide source changes")
        .on_activate(busy,cx.listener(move |this,_,_,cx| {
            let site = this.site_state_mut();
            if site.busy() { return; }
            let owner = site.source_owner();
            if let Some(active) = site.comparison.as_mut().filter(|c| owner.as_ref() == Some(&c.owner)
                && c.diff.as_ref().is_some_and(|d| d.review == review && d.file == file && d.page == current)) {
                active.clear_diff();
                active.cancel_restore();
                cx.notify();
            }
        }))))
}
