//! Search results and opt-in repairs stay bound to a single source form.
use super::*;

#[derive(Deserialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
struct Sample {
    line: usize,
    column: usize,
    context: String,
}

#[derive(Deserialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
struct Change {
    line: usize,
    column: usize,
    offset: usize,
    before: String,
    after: String,
    target: String,
}

#[derive(Deserialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
struct AssetMove {
    before: String,
    after: String,
    bytes: usize,
}

const MOVE_PAGE: usize = 8;

#[derive(Deserialize,PartialEq,Eq)]
#[serde(deny_unknown_fields)]
struct Row {
    path: String,
    count: usize,
    samples: Vec<Sample>,
    changes: Vec<Change>,
    manual: bool,
}

impl Row {
    // The editor holds BOM-free text. Verify every original path span before
    // review and the complete delivered text after the one checked save.
    fn verify_source(&self, original: &str, mut delivered: Option<&str>) -> Option<()> {
        let mut cursor = 0;
        for change in &self.changes {
            let prefix = original.get(cursor..change.offset)?;
            let end = change.offset.checked_add(change.before.len())?;
            if original.get(change.offset..end)? != change.before.as_str() { return None; }
            if let Some(text) = delivered {
                delivered = Some(text.strip_prefix(prefix)?.strip_prefix(change.after.as_str())?);
            }
            cursor = end;
        }
        if let Some(tail) = delivered {
            if original.get(cursor..)? != tail { return None; }
        }
        Some(())
    }
}

#[derive(Deserialize,PartialEq,Eq)]
#[serde(rename_all="camelCase",deny_unknown_fields)]
struct Report {
    id: String,
    revision: String,
    draft_hash: String,
    file: String,
    destination: String,
    action: String,
    query: String,
    digest: String,
    scanned: usize,
    files: Vec<Row>,
    #[serde(default)]
    moves: Vec<AssetMove>,
}

#[derive(Clone,PartialEq,Eq)]
pub(super) struct Review {
    report: std::sync::Arc<Report>,
    index: usize,
    selected: std::collections::BTreeSet<usize>,
    move_offset: usize,
    seen: usize,
}

impl Review {
    pub(super) fn has_repairs(&self) -> bool { !self.selected.is_empty() }
    pub(super) fn moves_seen(&self) -> bool {
        !self.report.moves.is_empty() && self.seen == self.report.moves.len()
    }

    pub(super) fn accepts_rename(&self, editor: &str, original: &str, delivered: &str) -> bool {
        // An asset stays binary throughout. Its referring file, if selected
        // for repair, can be anywhere in the review or absent altogether.
        let Some(index) = self.report.files.iter().position(|row| row.path == editor) else {
            return original == delivered;
        };
        if !self.selected.contains(&index) { return delivered == original; }
        let row = &self.report.files[index];
        !row.changes.is_empty() && row.verify_source(original,Some(delivered)).is_some()
    }

    pub(super) fn bind_repairs(&self, request: &mut Value, destination: &str, asset: bool) -> bool {
        if self.report.destination != destination || request["destination"] != destination
            || request["action"] != self.report.action || request["file"] != self.report.file
            || request["id"] != self.report.id || request["revision"] != self.report.revision
            || request["draftHash"] != self.report.draft_hash
        {
            return false;
        }
        if self.report.action == "moveAssets" {
            if !asset || !self.moves_seen() { return false; }
        } else if self.report.action == "moveFolder" {
            if asset || !self.moves_seen() { return false; }
        } else if self.has_repairs() && self.report.action != "rename" { return false; }
        if self.has_repairs() || asset || self.report.action == "moveFolder" {
            request["digest"] = json!(self.report.digest);
            request["selected"] = json!(self.selected);
        }
        true
    }
}

// An asset-move scan may flag unsupported syntax even when the old folder
// name did not appear literally in the file. Keep that manual-review row.
fn allows_zero_matches(action: Action, row: &Row, moved_file: &str) -> bool {
    let repairing = matches!(action, Action::MoveAssets | Action::MoveFolder | Action::Rename);
    (action == Action::Rename && row.path == moved_file)
        || (repairing && (row.manual || !row.changes.is_empty()))
}

impl Form {
    // The asset catalog is bound to the saved draft and contains every
    // image and font, including those outside the current visible page.
    // Independently derive the complete list shown before confirmation.
    fn valid_moves(&self, site: &SitesUi, report: &Report) -> bool {
        if self.action == Action::MoveFolder {
            let Some((old, _)) = self.file.rsplit_once('/') else { return false; };
            let Some(page) = site.source_page.as_ref() else { return false; };
            if self.asset.is_some() || !self.valid_destination(&report.destination)
                || report.moves.is_empty() || report.moves.len() > SOURCE_FILES || report.scanned != page.total
            { return false; }
            let mut before = std::collections::BTreeSet::new();
            let mut after = std::collections::BTreeSet::new();
            for row in &report.moves {
                if !before.insert(&row.before) || !after.insert(&row.after)
                    || LocalSitesActor::source_folder_target(&self.file, &report.destination, &row.before)
                        .as_deref() != Some(row.after.as_str())
                { return false; }
            }
            // Check the complete asset catalog and the visible text page against the plan.
            for row in page.assets.iter().chain(page.files.iter()) {
                if row.path.strip_prefix(old).is_some_and(|tail| tail.starts_with('/'))
                    && !report.moves.iter().any(|m| m.before == row.path && m.bytes == row.bytes)
                { return false; }
            }
            return report.moves.iter().any(|row| row.before == self.file);
        }
        if self.action != Action::MoveAssets { return report.moves.is_empty(); }
        let Some((old, _)) = self.file.rsplit_once('/') else { return false; };
        let Some(page) = site.source_page.as_ref() else { return false; };
        if self.asset.is_none() || !self.valid_destination(&report.destination)
            || report.moves.is_empty() || report.moves.len() > SOURCE_FILES || report.scanned != page.total
        {
            return false;
        }
        let mut expected = page.assets.iter().filter(|row| row.path.strip_prefix(old)
            .is_some_and(|tail| tail.starts_with('/')));
        for asset in &report.moves {
            let Some(row) = expected.next() else { return false; };
            if asset.before != row.path || asset.bytes != row.bytes
                || LocalSitesActor::asset_folder_target(&self.file, &report.destination, &row.path)
                    .as_deref() != Some(asset.after.as_str())
            {
                return false;
            }
        }
        expected.next().is_none()
    }

    pub(in super::super) fn review_result(
        &self, site: &mut SitesUi, destination: &str, result: Result<Value,HostError>, cx: &App,
    ) -> bool {
        if self.review.is_some() || site.source_form.as_ref() != Some(self) || !self.ready(site,cx)
            || site.source_path.read(cx).value().as_ref() != destination { return false; }
        let Some(report) = result.ok().and_then(|v|serde_json::from_value::<Report>(v).ok()) else { return false; };
        let folder = self.moving_folder();
        let repairing = self.action == Action::Rename || folder;
        let query = if self.action == Action::Search { destination }
            else if folder { self.file.rsplit('/').nth(1).unwrap_or("") }
            else { self.file.rsplit('/').next().unwrap_or("") };
        if report.id != self.owner.id || report.draft_hash != self.owner.draft_hash
            || report.revision != self.owner.revision || report.file != self.file
            || report.action != self.action.name() || report.destination != destination
            || report.query != query || query.is_empty() || !valid_hash(&report.digest) || !self.valid_moves(site, &report)
            || !(1..=SOURCE_FILES).contains(&report.scanned) || report.files.len() > report.scanned
        {
            return false;
        }
        let sorted = if self.action == Action::Rename && self.asset.is_none() {
            let Some((moved,others)) = report.files.split_first() else { return false; };
            if moved.path != self.file || others.iter().any(|row|row.path == self.file) { return false; }
            others
        } else { report.files.as_slice() };
        if !sorted.windows(2).all(|w|w[0].path.encode_utf16().cmp(w[1].path.encode_utf16()).is_lt()) {
            return false;
        }
        for row in &report.files {
            if !valid_source_path(&row.path) || row.count > file_buffers::FILE_BYTES
                || self.asset.is_some() && row.path == self.file
                || folder && site.source_page.as_ref().is_some_and(|page|
                    page.assets.iter().any(|asset| asset.path == row.path))
                || repairing && row.path == self.editor()
                    && site.buffers.saved_source().and_then(|text| row.verify_source(text,None)).is_none()
                || row.count == 0 && !allows_zero_matches(self.action, row, &self.file)
                || row.samples.len() != row.count.min(8)
                || row.samples.iter().any(|s|s.line == 0 || s.column == 0 || s.context.len() > 4096
                    || if self.action == Action::Search { LocalSitesActor::reference_first(&s.context, query).is_none() }
                       else { !s.context.contains(query) })
                || row.changes.len() > 32 || !row.changes.is_empty() && (!repairing || row.manual)
                || row.changes.windows(2).any(|pair| pair[0].offset.saturating_add(pair[0].before.len()) > pair[1].offset)
                || row.changes.iter().any(|d|d.line == 0 || d.column == 0 || d.before == d.after
                    || d.offset.saturating_add(d.before.len()) > file_buffers::FILE_BYTES || !valid_source_path(&d.target)
                    || self.action == Action::MoveAssets && !report.moves.iter().any(|asset| asset.after == d.target
                        && LocalSitesActor::verifies_asset_link(&row.path, &d.before, &d.after, &asset.before, &asset.after))
                    || self.action == Action::MoveFolder && {
                        let relocated = report.moves.iter().find(|m| m.before == row.path)
                            .map_or(row.path.as_str(), |m| m.after.as_str());
                        let old_target = report.moves.iter().find(|m| m.after == d.target)
                            .map_or(d.target.as_str(), |m| m.before.as_str());
                        !LocalSitesActor::verifies_folder_link(&row.path, relocated, &d.before,
                            &d.after, old_target, &d.target)
                    }
                    || !folder && row.path != self.file && d.target != destination
                    || d.before.is_empty() || d.after.is_empty() || d.before.len() > 1024 || d.after.len() > 1024)
            { return false; }
        }
        let mut form = self.clone();
        form.review = Some(Review {
            move_offset:0, seen:report.moves.len().min(MOVE_PAGE),
            report:std::sync::Arc::new(report), index:0, selected:Default::default(),
        });
        site.source_form = Some(form);
        true
    }

    pub(in super::super) fn accepts_match(
        &self, site: &SitesUi, file: &str, query: &str, opened: &Open, cx: &App,
    ) -> bool {
        self.action == Action::Search && site.source_form.as_ref() == Some(self) && self.ready(site,cx)
            && self.clean_editor(site,cx)
            && self.review.as_ref().is_some_and(|review|site.source_path.read(cx).value().as_ref() == review.report.query.as_str()
                && LocalSitesActor::reference_first(query, &review.report.query) == Some(0)
                && query.len() == review.report.query.len()
                && review.report.files.get(review.index).is_some_and(|row|row.path == file))
            && opened.matches(&self.owner) && opened.file.as_deref() == Some(file)
            && opened.text.as_deref().is_some_and(|text|text.contains(query))
    }
}

fn move_list<T: SitesScreen>(
    mut panel: Stateful<Div>, form: &Form, review: &Review, disabled: bool, cx: &mut Context<T>,
) -> Stateful<Div> {
    let rows = &review.report.moves;
    let start = review.move_offset;
    let end = (start + MOVE_PAGE).min(rows.len());
    let bytes = rows.iter().map(|r| r.bytes).sum::<usize>();
    let noun = if form.action == Action::MoveFolder { "Files" } else { "Assets" };
    let title = format!("{noun} {}–{end} of {} · {bytes} bytes total", start + 1, rows.len());
    panel = panel.child(div().id("ordinary.sites.moves.heading")
        .role(Role::Heading).aria_label(title.clone()).child(title));
    for row in &rows[start..end] {
        panel = panel.child(format!("{} → {} · {} bytes", visible_source_path(&row.before),
            visible_source_path(&row.after), row.bytes));
    }
    if rows.len() > MOVE_PAGE {
        let mut nav = div().flex().flex_wrap().gap_1();
        for (id, label, offset) in [
            ("ordinary.sites.moves.previous", "Previous destinations", start.checked_sub(MOVE_PAGE)),
            ("ordinary.sites.moves.next", "Next destinations", (end < rows.len()).then_some(end)),
        ] {
            let original = form.clone();
            nav = nav.child(Button::new(id).label(label).on_activate(disabled || offset.is_none(),
                cx.listener(move |this, _, w, cx| {
                    let Some(offset) = offset else { return; };
                    if this.site_actions_blocked() || this.preview_active() { return; }
                    let site = this.site_state_mut();
                    if site.source_form.as_ref() != Some(&original) || !original.ready(site,cx)
                        || site.composing(w,cx) { return; }
                    if let Some(current) = site.source_form.as_mut().and_then(|f| f.review.as_mut()) {
                        current.move_offset = offset;
                        current.seen = current.seen.max((offset + MOVE_PAGE).min(current.report.moves.len()));
                        cx.notify();
                    }
                })));
        }
        panel = panel.child(nav);
        if !review.moves_seen() {
            panel = panel.child("Review the remaining destinations before confirming the move.");
        }
    }
    panel
}

// Directory URLs often omit index.html. Search the final directory component
// broadly so both `about` and `about/` can be reviewed, including relative URLs.
fn directory_index_query(file: &str) -> Option<&str> {
    let (folder, name) = file.rsplit_once('/')?;
    if name != "index.html" { return None; }
    let component = folder.rsplit('/').next()?;
    (!component.is_empty()).then_some(component)
}

// URL path encodings are byte based, including non-ASCII UTF-8. The broad
// text search deliberately preserves case and does not interpret links.
fn encoded_directory_query(component: &str, all: bool) -> String {
    let mut encoded = String::new();
    for &byte in component.as_bytes() {
        if !all && (byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~')) {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

#[::core::prelude::v1::test]
fn directory_query_encoding_uses_utf8_url_bytes() {
    assert_eq!(encoded_directory_query("Café menu", false), "Caf%C3%A9%20menu");
    assert_eq!(encoded_directory_query("a%", false), "a%25");
    assert_eq!(encoded_directory_query("a-", true), "%61%2D");
    assert_eq!(encoded_directory_query("about", false), "about");
}

#[::core::prelude::v1::test]
fn directory_index_search_query_is_scoped_to_nested_index_pages() {
    assert_eq!(directory_index_query("about/index.html"), Some("about"));
    assert_eq!(directory_index_query("docs/about/index.html"), Some("about"));
    assert_eq!(directory_index_query("index.html"), None);
    assert_eq!(directory_index_query("about/contact.html"), None);
    assert_eq!(directory_index_query("/index.html"), None);
}

pub(super) fn panel<T: SitesScreen>(
    this: &T, mut panel: Stateful<Div>, form: &Form, busy: bool, cx: &mut Context<T>,
) -> Stateful<Div> {
    let active = form.clone();
    let disabled = busy || !form.ready(this.site_state(),cx);
    let Some(review) = &form.review else {
        if form.asset.is_none() && matches!(form.action, Action::Rename | Action::Remove) {
            if let Some(query) = directory_index_query(&form.file) {
                let common = encoded_directory_query(query, false);
                let fully_encoded = encoded_directory_query(query, true);
                panel = panel.child("Directory links may omit index.html. Search folder names to review relative links. These are text searches, so check mixed encodings and dynamic links manually. Starting a search clears this form.");
                for (id, label, term) in [
                    ("ordinary.sites.refs.directory_search", "Find directory links", query.to_owned()),
                    ("ordinary.sites.refs.directory_encoded", "Find URL-encoded folder name", common),
                    ("ordinary.sites.refs.directory_fully_encoded", "Find fully encoded folder name", fully_encoded),
                ] {
                    if term.encode_utf16().count() > 512 { continue; }
                    if id == "ordinary.sites.refs.directory_encoded" && term == query { continue; }
                    let original = form.clone();
                    panel = panel.child(Button::new(id).label(label)
                        .on_activate(disabled, cx.listener(move |this,_,w,cx| {
                            if this.site_actions_blocked() || this.preview_active() { return; }
                            let site = this.site_state_mut();
                            if site.source_form.as_ref() != Some(&original) || !original.ready(site,cx)
                                || site.composing(w,cx) { return; }
                            let mut search = original.clone();
                            search.action = Action::Search;
                            search.review = None;
                            site.source_path.update(cx, |field,cx| {
                                field.set_value(term.clone(),w,cx);
                                field.focus(w,cx);
                            });
                            site.source_form = Some(search);
                            site.message = "Search saved files, then return to rename or remove the page.".into();
                            cx.notify();
                        })));
                }
            }
        }
        let label = match form.action {
            Action::Search => "Search saved files",
            Action::Rename => "Find references and review repairs",
            Action::MoveAssets | Action::MoveFolder => "Review destinations and links",
            _ => "Find references before removing",
        };
        return panel.child(Button::new("ordinary.sites.refs.scan").label(label)
            .on_activate(disabled,cx.listener(move |this,_,w,cx| {
                if this.site_actions_blocked() || this.preview_active() { return; }
                let site = this.site_state();
                if site.source_form.as_ref() != Some(&active) || !active.ready(site,cx) || site.composing(w,cx) { return; }
                let destination = site.source_path.read(cx).value().to_string();
                if active.action == Action::Search && destination.trim().is_empty() {
                    this.site_state_mut().message = "Enter text or a path to find.".into();
                } else if matches!(active.action, Action::Rename | Action::MoveAssets | Action::MoveFolder) && !active.valid_destination(&destination) {
                    this.site_state_mut().message = if active.moving_folder() {
                        "Enter an unused relative folder outside the current folder."
                    } else if active.asset.is_some() {
                        "Use a new relative path with the same image or font type."
                    } else {
                        "Enter a different relative path to review the rename."
                    }.into();
                } else if let Some(message) = active.folder_issue(site, &destination) {
                    this.site_state_mut().message = message;
                } else {
                    let owner = &active.owner;
                    let mut request = json!({"operation":"sourceReferences","action":active.action.name(),
                        "id":owner.id,"revision":owner.revision,"draftHash":owner.draft_hash,
                        "file":active.file,"destination":destination});
                    active.bind_asset(&mut request);
                    this.site_state_mut().message = "Searching saved source files…".into();
                    this.start_site(request,Purpose::References {form:active.clone(),destination});
                }
                cx.notify();
            })));
    };
    let report = &review.report;
    let files = &report.files;
    let total = files.iter().map(|row|row.count).sum::<usize>();
    let matching = files.iter().filter(|row|row.count != 0).count();
    let summary = if form.moving_folder() {
        panel = move_list(panel, form, review, disabled, cx);
        let repairs = files.iter().map(|row| row.changes.len()).sum::<usize>();
        let manual = files.iter().filter(|row| row.manual).count();
        let manual_label = if manual == 1 { "file needs" } else { "files need" };
        format!("{repairs} proposed link changes · {manual} {manual_label} manual review · {} text files scanned · {total} folder-name matches", report.scanned)
    } else {
        format!("{total} matches in {matching} of {} text files · “{}”",
            report.scanned,visible_source_path(&report.query))
    };
    panel = panel.child(div().id("ordinary.sites.refs.count").role(Role::Status).child(summary));
    if form.asset.is_some() && form.action == Action::Remove {
        panel = panel.child("Removing the asset leaves every link unchanged. Any links to it will break.");
    }
    if matches!(form.action, Action::Rename | Action::MoveAssets | Action::MoveFolder) {
        let manual = files.iter().filter(|row| row.manual).count();
        panel = panel.child(div().id("ordinary.sites.refs.review-destination").role(Role::Status)
            .child(format!("Reviewed destination: {} → {} · {} files require manual review",
                visible_source_path(&form.file), visible_source_path(&report.destination), manual)));
        panel = panel.child("Review each file before including it. Repairs cover unambiguous local links, including supported percent-encoded paths, in quoted HTML attributes, simple responsive image lists, CSS URLs and CSS imports. Check scripts, escaped paths and files with more than 32 repairs manually.")
            .child(if form.moving_folder() {
                "Relative links may need repairs even without a folder-name match. Check encoded paths, spaces and non-ASCII names manually. Unselected files stay unchanged and their links may break."
            } else if form.asset.is_some() {
                "Only selected files will be updated. Other links to the old asset path may break."
            } else {
                "The first file shows links inside the moved file. The remaining files may link to its old path. Only selected changes will be saved with the rename."
            })
            .child(format!("{} files selected for repairs",review.selected.len()));
        for &selected in &review.selected {
            if let Some(row) = files.get(selected) {
                panel = panel.child(format!("✓ {} · {} changes", visible_source_path(&row.path),row.changes.len()));
            }
        }
    }
    let label = if form.action == Action::Search { "Edit search" } else { "Clear review and selections" };
    panel = panel.child(Button::new("ordinary.sites.refs.clear").label(label)
        .on_activate(disabled,cx.listener(move |this,_,w,cx| {
            if this.site_actions_blocked() || this.preview_active() { return; }
            let site = this.site_state_mut();
            if site.source_form.as_ref() != Some(&active) || !active.ready(site,cx) || site.composing(w,cx) { return; }
            if let Some(form) = &mut site.source_form { form.review = None; }
            site.message.clear();
            cx.notify();
        })));
    let index = review.index;
    let Some(row) = files.get(index) else { return panel; };
    let moving = form.action == Action::Rename && form.asset.is_none() && index == 0;
    let heading = if moving {
        format!("1 of {} · Moved file · {} → {}",files.len(),visible_source_path(&row.path),
            visible_source_path(&report.destination))
    } else {
        format!("{} of {} · {} · {} matches",index+1,files.len(),visible_source_path(&row.path),row.count)
    };
    panel = panel.child(div().id("ordinary.sites.refs.file").role(Role::Heading).aria_label(heading.clone()).child(heading));
    let mut controls = div().flex().flex_wrap().gap_1();
    for (id,label,target) in [
        ("ordinary.sites.refs.prev","Previous file",index.checked_sub(1)),
        ("ordinary.sites.refs.next","Next file",(index+1 < files.len()).then_some(index+1)),
    ] {
        let active = form.clone();
        controls = controls.child(Button::new(id).label(label).on_activate(disabled || target.is_none(),
            cx.listener(move |this,_,w,cx| {
                if this.site_actions_blocked() || this.preview_active() { return; }
                let Some(target) = target else { return; };
                let site = this.site_state_mut();
                if site.source_form.as_ref() != Some(&active) || !active.ready(site,cx) || site.composing(w,cx) { return; }
                if let Some(r) = site.source_form.as_mut().and_then(|f|f.review.as_mut()) { r.index = target; }
                cx.notify();
            })));
    }
    if form.action == Action::Search {
        let active = form.clone();
        let file = row.path.clone();
        // Use the exact spelling from the verified preview so the editor's
        // case-sensitive in-file finder selects the same result.
        let search_query = report.query.clone();
        let query = row.samples.first().and_then(|sample| {
            let at = LocalSitesActor::reference_first(&sample.context, &report.query)?;
            sample.context.get(at..at + report.query.len()).map(str::to_owned)
        }).unwrap_or_else(|| report.query.clone());
        controls = controls.child(Button::new("ordinary.sites.refs.open").label("Open first match")
            .on_activate(disabled || !form.clean_editor(this.site_state(),cx),cx.listener(move |this,_,w,cx| {
                if this.site_actions_blocked() || this.preview_active() { return; }
                let site = this.site_state();
                if site.source_form.as_ref() != Some(&active) || !active.ready(site,cx) || site.composing(w,cx)
                    || !active.clean_editor(site,cx) || site.source_path.read(cx).value().as_ref() != search_query.as_str() { return; }
                let owner = &active.owner;
                this.start_site(json!({"operation":"resumeBuffer","id":owner.id,"draftHash":owner.draft_hash,
                    "revision":owner.revision,"file":file}),
                    Purpose::OpenMatch{form:active.clone(),file:file.clone(),query:query.clone()});
                cx.notify();
            })));
    }
    panel = panel.child(controls);
    if moving {
        panel = panel.child("Relative paths are checked against the new folder. Only links to existing site files and the moved file itself are eligible. Check dynamic links manually.");
        if row.count > 0 { panel = panel.child("References to the original filename"); }
    }
    for hit in &row.samples {
        panel = panel.child(format!("Line {}, column {} · {}",hit.line,hit.column,visible_source_path(&hit.context)));
    }
    if row.count > row.samples.len() {
        panel = panel.child(format!("{} more matches in this file",row.count-row.samples.len()));
    }
    if matches!(form.action, Action::Rename | Action::MoveAssets | Action::MoveFolder) {
        if row.manual { return panel.child("Review this file manually. Automatic repair could not prove the links are safe to update. Possible reasons include ambiguous relative paths, unsupported syntax or encodings, or the file exceeding repair limits."); }
        if row.changes.is_empty() { return panel.child("No eligible path changes found. Check any other references manually."); }
        panel = panel.child(format!("{} proposed path changes · queries and fragments stay in place",row.changes.len()));
        for diff in &row.changes {
            panel = panel.child(format!("Line {}, column {} · Target {}\n− {}\n+ {}",diff.line,diff.column,
                visible_source_path(&diff.target),visible_source_path(&diff.before),visible_source_path(&diff.after)));
        }
        let active = form.clone();
        let selected = review.selected.contains(&index);
        let label = if selected { "Remove this file from repairs" }
            else if moving { "Include repairs inside the moved file" } else { "Include these repairs" };
        panel = panel.child(Button::new("ordinary.sites.refs.select").label(label)
            .on_activate(disabled,cx.listener(move |this,_,w,cx| {
                if this.site_actions_blocked() || this.preview_active() { return; }
                let site = this.site_state_mut();
                if site.source_form.as_ref() != Some(&active) || !active.ready(site,cx) || site.composing(w,cx) { return; }
                if let Some(r) = site.source_form.as_mut().and_then(|f|f.review.as_mut()) {
                    if selected { r.selected.remove(&index); } else { r.selected.insert(index); }
                }
                cx.notify();
            })));
    }
    panel
}

#[::core::prelude::v1::test]
fn folder_move_confirmation_requires_all_destinations_and_binds_empty_selection() {
    let report = Report { id:"site".into(), revision:"rev".into(), draft_hash:"draft".into(),
        file:"old/index.html".into(), destination:"new".into(), action:"moveFolder".into(),
        query:"old".into(), digest:"digest".into(), scanned:1, files:vec![],
        moves:vec![AssetMove { before:"old/index.html".into(), after:"new/index.html".into(), bytes:1 }] };
    let mut review = Review { report:std::sync::Arc::new(report), index:0,
        selected:Default::default(), move_offset:0, seen:0 };
    let mut request = json!({"id":"site","revision":"rev","draftHash":"draft",
        "file":"old/index.html","destination":"new","action":"moveFolder"});
    assert!(!review.bind_repairs(&mut request,"new",false));
    review.seen = 1;
    assert!(review.bind_repairs(&mut request,"new",false));
    assert_eq!(request["digest"], "digest");
    assert_eq!(request["selected"], json!([]));
    assert!(!review.bind_repairs(&mut request,"other",false));
    assert!(!review.bind_repairs(&mut request,"new",true));
}

#[::core::prelude::v1::test]
fn repair_selection_binds_reviewed_owner_and_preserves_unselected_files() {
    let report = Report { id:"site".into(), revision:"rev".into(), draft_hash:"draft".into(),
        file:"old.html".into(), destination:"new.html".into(), action:"rename".into(),
        query:"old.html".into(), digest:"digest".into(), scanned:2, moves:vec![],
        files:vec![
            Row { path:"old.html".into(), count:1, samples:vec![], manual:false,
                changes:vec![Change { line:1, column:1, offset:0, before:"old.html".into(), after:"new.html".into(), target:"new.html".into() }] },
            Row { path:"manual.html".into(), count:1, samples:vec![], changes:vec![], manual:true },
        ] };
    let mut review = Review { report:std::sync::Arc::new(report), index:0,
        selected:Default::default(), move_offset:0, seen:0 };
    review.selected.insert(0);
    let original = json!({"id":"site","revision":"rev","draftHash":"draft",
        "file":"old.html","destination":"new.html","action":"rename"});
    let mut request = original.clone();
    assert!(review.bind_repairs(&mut request,"new.html",false));
    assert_eq!(request["selected"], json!([0]));
    assert_eq!(request["digest"], "digest");
    assert!(review.accepts_rename("old.html", "old.html", "new.html"));
    assert!(!review.accepts_rename("old.html", "old.html", "old.html"));
    assert!(review.accepts_rename("manual.html", "keep", "keep"));
    assert!(!review.accepts_rename("manual.html", "keep", "changed"));
    for field in ["id", "revision", "draftHash", "file", "destination", "action"] {
        let mut changed = original.clone();
        changed[field] = json!("different");
        assert!(!review.bind_repairs(&mut changed,"new.html",false), "{field}");
    }
}

#[::core::prelude::v1::test]
fn asset_move_keeps_zero_match_manual_rows_without_relaxing_search() {
    let mut row = Row { path:"index.html".into(), count:0, samples:vec![], changes:vec![], manual:true };
    assert!(allows_zero_matches(Action::MoveAssets, &row, "assets/icon.png"));
    assert!(allows_zero_matches(Action::MoveFolder, &row, "assets/index.html"));
    assert!(allows_zero_matches(Action::Rename, &row, "old.html"));
    assert!(!allows_zero_matches(Action::Search, &row, "assets/icon.png"));
    row.manual = false;
    assert!(!allows_zero_matches(Action::MoveAssets, &row, "assets/icon.png"));
    assert!(!allows_zero_matches(Action::MoveFolder, &row, "assets/index.html"));
    row.path = "old.html".into();
    assert!(allows_zero_matches(Action::Rename, &row, "old.html"));
}
