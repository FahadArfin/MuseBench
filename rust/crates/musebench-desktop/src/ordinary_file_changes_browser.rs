use gpui_kit::component::input::{Input, InputEvent, InputState};
use musebench_platform::ordinary_profile::{SavedRefreshResult, SavedReportFile};
use std::collections::{BTreeMap, BTreeSet};

const FILES_PER_PAGE: usize = 24;
static NEXT_CHANGE_LIST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

struct ChangeEntry {
    path: String,
    search: String,
    status: String,
    binary: bool,
    counts: Option<(u64, u64)>,
    approximate: bool,
    unchanged: Option<String>,
}

pub(super) struct ChangeIndex {
    files: Vec<ChangeEntry>,
    order: Vec<usize>,
    ranks: Vec<usize>,
}
impl ChangeIndex {
    pub(super) fn workspace(result: &SavedRefreshResult) -> Self {
        Self::sorted(result.changes.iter().map(|r| ChangeEntry {
            search: r.path.to_lowercase(), path: r.path.clone(), status: r.status.clone(),
            binary: r.binary, approximate: r.approximate,
            counts: (!r.binary && !(r.approximate && r.additions == 0 && r.deletions == 0))
                .then_some((r.additions as u64, r.deletions as u64)),
            unchanged: None,
        }).collect())
    }
    fn capture(items: Vec<SavedReportFile>) -> Self {
        Self::sorted(items.into_iter().map(|r| ChangeEntry {
            search: r.path.to_lowercase(), path: r.path, status: r.status, binary: r.binary,
            counts: r.counts, approximate: r.approximate,
            unchanged: None,
        }).collect())
    }
    fn sorted(files: Vec<ChangeEntry>) -> Self {
        let mut order: Vec<_> = (0..files.len()).collect();
        order.sort_unstable_by(|&a, &b| files[a].search.cmp(&files[b].search)
            .then_with(|| files[a].path.cmp(&files[b].path)));
        let mut ranks = vec![0; files.len()];
        for (rank, &i) in order.iter().enumerate() { ranks[i] = rank; }
        Self { files, order, ranks }
    }
}

#[derive(Default)]
struct Totals {
    files: usize,
    changed: usize,
    reviewed: usize,
    unknown: usize,
    binary: usize,
    estimated: bool,
    added: u128,
    removed: u128,
}
impl Totals {
    fn add(&mut self, row: &ChangeEntry, reviewed: bool) {
        self.files += 1;
        self.changed += usize::from(row.unchanged.is_none());
        self.reviewed += usize::from(reviewed);
        if row.binary {
            self.binary += 1;
        } else if let Some((a, d)) = row.counts {
            self.added += u128::from(a);
            self.removed += u128::from(d);
            self.estimated |= row.approximate;
        } else {
            self.unknown += 1;
        }
    }
    fn label(&self) -> String {
        let text = self.files - self.binary;
        if self.binary > 0 && text == 0 { return format!("{} binary", self.binary); }
        let mut result = if text == self.unknown { "Line counts unavailable".to_string() }
            else { format!("+{} −{}", self.added, self.removed) };
        if self.binary > 0 { result.push_str(&format!(" · {} binary", self.binary)); }
        if self.estimated { result.push_str(" · approximate"); }
        if self.unknown > 0 && self.unknown < text {
            result.push_str(&format!(" · {} uncounted", self.unknown));
        }
        result
    }
}

impl ChangeEntry {
    fn label(&self, reviewed: bool) -> String {
        let mut counts = Totals::default();
        counts.add(self, reviewed);
        let lines = if self.binary { "Binary".into() } else { counts.label() };
        format!("{} · {lines}{}", self.status, if reviewed { " · Reviewed" } else { "" })
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Filter { All, Added, Modified, Deleted, Binary, Remaining, Reviewed, Unchanged }
impl Filter {
    fn matches(self, row: &ChangeEntry, reviewed: bool) -> bool {
        match self {
            Self::All => true,
            Self::Added => row.status == "added",
            Self::Modified => row.status == "modified",
            Self::Deleted => row.status == "deleted",
            Self::Binary => row.binary,
            Self::Unchanged => row.unchanged.is_some(),
            Self::Remaining => !reviewed,
            Self::Reviewed => reviewed,
        }
    }
}

enum ChangeRow {
    Directory(String, Totals),
    File(usize),
}
#[derive(Clone, Copy, PartialEq, Eq)]
struct ChangeKey { capture: bool, serial: u64 }

pub(super) struct ChangeBrowser {
    owner: Selection,
    key: ChangeKey,
    capture: Option<(String, String)>,
    index: ChangeIndex,
    query: Entity<InputState>,
    page_input: Entity<InputState>,
    _watch: Subscription,
    _keyboard: Subscription,
    search: String,
    directory: String,
    grouped_search: bool,
    filter: Filter,
    reviewed: BTreeSet<usize>,
    guide: Option<LocalGuide>,
    recovered: RecoveredNotes,
    notes_copy: Option<NotesCopyReview>,
    protected_notes: Option<ProtectedNotesReview>,
    matched: Vec<usize>,
    visible: Vec<ChangeRow>,
    totals: Totals,
    cursor: usize,
    selected: Option<usize>,
    version: u64,
    pub(super) full_context: bool,
    pub(super) show_whitespace: bool,
    pub(super) all_files: bool,
    indexed_all: bool,
    diff_rows: Option<usize>,
    hunks: HunkNavigation,
    versions: Option<Result<Vec<(musebench_platform::ordinary_profile::SavedReportRun, String)>, String>>,
}

impl ChangeBrowser {
    pub(super) fn new(owner: Selection, capture: Option<(String, String)>, index: ChangeIndex,
        w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let key = ChangeKey { capture: capture.is_some(),
            serial: NEXT_CHANGE_LIST.fetch_add(1, std::sync::atomic::Ordering::Relaxed) };
        let query = cx.new(|cx| InputState::new(w, cx).placeholder("Search file paths")
            .validate(|s, _| !s.chars().any(char::is_control) && s.encode_utf16().count() <= 500));
        let page_input = cx.new(|cx| InputState::new(w, cx).placeholder("Page")
            .validate(|s, _| s.len() <= 7 && s.bytes().all(|c| c.is_ascii_digit())));
        let watch = cx.subscribe_in(&query, w, move |v, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(browser) = v.current_changes_mut(key) {
                    if browser.grouped_search { browser.directory.clear(); }
                    browser.search = input.read(cx).value().trim().replace('\\', "/").to_lowercase();
                    browser.rebuild(false);
                    cx.notify();
                }
            }
        });
        let target = cx.weak_entity();
        let focus = query.read(cx).focus_handle(cx);
        let keyboard = cx.intercept_keystrokes(move |event, w, cx| {
            let k = &event.keystroke;
            if event.input_preference != InputPreference::KeyBindings || !focus.is_focused(w)
                || k.modifiers.alt || k.modifiers.platform || k.modifiers.control || k.modifiers.shift
                || !matches!(k.key.as_str(), "up" | "down" | "enter" | "pageup" | "pagedown" | "escape"
                    | "home" | "end" | "left" | "right")
                || super::shortcuts::native_composition() { return; }
            let _ = target.update(cx, |v, cx| {
                if v.navigate_change_list(key, k.key.as_str(), w, cx) {
                    w.prevent_default();
                    cx.stop_propagation();
                }
            });
        });
        let mut browser = Self { owner, key, capture, index, query, page_input, _watch: watch, _keyboard: keyboard,
            search: String::new(), directory: String::new(), grouped_search: false, filter: Filter::All, reviewed: BTreeSet::new(), guide: None, recovered: RecoveredNotes::default(), notes_copy: None, protected_notes: None,
            matched: Vec::new(), visible: Vec::new(), totals: Totals::default(), cursor: 0, selected: None, version: 0,
            full_context: false, show_whitespace: false, diff_rows: None, hunks: HunkNavigation::default(), versions: None, all_files: false, indexed_all: false };
        browser.rebuild(false);
        browser
    }

    fn showing_folders(&self) -> bool {
        self.search.is_empty() || self.grouped_search
    }

    // A folder shows direct children. Searching spans the complete index,
    // including directories and files outside the current visible page.
    fn rebuild(&mut self, reveal: bool) {
        self.version = self.version.wrapping_add(1);
        let mut folders = BTreeMap::<String, Totals>::new();
        self.matched.clear();
        self.visible.clear();
        self.totals = Totals::default();
        let folders_visible = self.showing_folders();
        let prefix = if self.directory.is_empty() { String::new() } else { format!("{}/", self.directory) };
        for &i in &self.index.order {
            let row = &self.index.files[i];
            if row.unchanged.is_some() && !self.all_files { continue; }
            let reviewed = self.reviewed.contains(&i);
            if !self.filter.matches(row, reviewed) || !row.search.contains(&self.search) { continue; }
            self.matched.push(i);
            self.totals.add(row, reviewed);
            if folders_visible {
                let Some(rest) = row.path.strip_prefix(prefix.as_str()) else { continue };
                if let Some((child, _)) = rest.split_once('/') {
                    folders.entry(child.to_owned()).or_default().add(row, reviewed);
                    continue;
                }
            }
            self.visible.push(ChangeRow::File(i));
        }
        let mut nodes: Vec<_> = folders.into_iter().map(|(name, counts)| ChangeRow::Directory(name, counts)).collect();
        nodes.append(&mut self.visible);
        self.visible = nodes;
        self.cursor = if reveal {
            self.visible.iter().position(|r| matches!(r, ChangeRow::File(i) if Some(*i) == self.selected))
                .unwrap_or_else(|| self.cursor.min(self.visible.len().saturating_sub(1)))
        } else { 0 };
    }

    pub(super) fn record_counts(&mut self, i: usize, stats: Option<DiffStats>) {
        let counts = stats.as_ref().map(|s| s.counts);
        self.hunks.loaded(stats);
        self.version = self.version.wrapping_add(1);
        self.diff_rows = counts.map(|(_, _, _, rows)| rows);
        if let (Some(row), Some((a, d, approximate, _))) = (self.index.files.get_mut(i), counts) {
            row.counts = Some((a, d));
            row.approximate = approximate;
            self.rebuild(true);
        }
    }

    pub(super) fn is_selected(&self, index: usize) -> bool {
        self.selected == Some(index) && index < self.index.files.len()
    }

    pub(super) fn workspace_entry(&self, i: usize) -> Option<(&str, Option<&str>)> {
        let row = self.index.files.get(i)?;
        (!self.key.capture && (self.all_files || row.unchanged.is_none()))
            .then_some((row.path.as_str(), row.unchanged.as_deref()))
    }

    pub(super) fn has_output_source(&self, path: &str) -> bool {
        if self.key.capture { return false; }
        let key = path.to_lowercase();
        let at = self.index.order.partition_point(|&i| self.index.files[i].search < key);
        let mut matches = self.index.order[at..].iter().map(|&i| &self.index.files[i])
            .take_while(|row| row.search == key);
        matches.next().is_some_and(|row| row.path == path && !row.binary && row.status != "deleted"
            && (self.all_files || row.unchanged.is_none())) && matches.next().is_none()
    }

    fn choose(&mut self, i: usize) {
        self.diff_rows = None;
        self.hunks = HunkNavigation::default();
        if self.selected != Some(i) { self.versions = None; }
        self.selected = Some(i);
        if self.showing_folders() {
            self.directory = self.index.files[i].path.rsplit_once('/').map_or("", |(parent, _)| parent).to_owned();
        }
        self.rebuild(true);
    }

    fn id(&self, suffix: &str) -> String {
        let prefix = if self.key.capture { "ordinary.saved.reports" } else { "ordinary.saved.files" };
        format!("{prefix}.{suffix}")
    }
}

include!("ordinary_file_hunks.rs");
include!("ordinary_file_changes_controls.rs");
include!("ordinary_file_guided_review.rs");
include!("ordinary_file_review_drafts.rs");
include!("ordinary_file_versions.rs");
include!("ordinary_file_workspace.rs");

#[cfg(test)]
mod file_browser_navigation_tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn file_browser_navigation_restores_exact_parent_folder() {
        let rows = vec![
            ChangeRow::Directory("pkg-old".into(), Totals::default()),
            ChangeRow::Directory("pkg".into(), Totals::default()),
            ChangeRow::File(1),
        ];
        assert_eq!(return_folder_index("src/pkg", "src", &rows), Some(1));
        assert_eq!(return_folder_index("src/pkg", "", &rows), None);
        assert_eq!(return_folder_index("pkg", "", &rows), Some(1));
        assert_eq!(return_folder_index("src/pkg", "sr", &rows), None);
    }

    #[::core::prelude::v1::test]
    fn file_browser_navigation_only_counts_known_text_lines() {
        let mut row = ChangeEntry {
            path:"img.bin".into(), search:"img.bin".into(), status:"modified".into(),
            binary:true, counts:None, approximate:false, unchanged:None,
        };
        let mut totals = Totals::default();
        totals.add(&row, false);
        assert_eq!(totals.label(), "1 binary");
        row.binary = false;
        row.counts = Some((55,12));
        totals.add(&row, true);
        assert_eq!(totals.label(), "+55 −12 · 1 binary");
        assert_eq!(totals.unknown, 0);
        row.counts = None;
        totals.add(&row, false);
        assert_eq!(totals.unknown, 1);
        assert_eq!(totals.label(), "+55 −12 · 1 binary · 1 uncounted");
    }

    #[::core::prelude::v1::test]
    fn file_browser_navigation_excludes_unchanged_from_changed_count() {
        let mut row = ChangeEntry {
            path:"src/lib.rs".into(), search:"src/lib.rs".into(), status:"modified".into(),
            binary:false, counts:Some((3,1)), approximate:false, unchanged:None,
        };
        let mut totals=Totals::default();
        totals.add(&row,true);
        assert!(!Filter::Unchanged.matches(&row,true));
        row.unchanged=Some("retained file digest".into());
        row.status="unchanged".into();
        row.counts=Some((0,0));
        totals.add(&row,false);
        assert!(Filter::Unchanged.matches(&row,false));
        assert_eq!((totals.files,totals.changed,totals.reviewed,totals.added,totals.removed),(2,1,1,3,1));
    }
}
