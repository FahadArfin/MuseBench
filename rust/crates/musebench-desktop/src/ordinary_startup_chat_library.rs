use super::*;
use gpui_kit::component::{
    input::{Input, InputEvent, InputState},
    Icon,
};
use musebench_platform::ordinary_profile::{SavedChatChange, SavedImports};

#[path = "ordinary_startup_chat_removal.rs"]
mod removal;
use removal::Removal;
#[path = "ordinary_chat_library_reader.rs"]
mod reader;
#[path = "ordinary_chat_library_imports.rs"]
mod import_results;
#[cfg(feature = "standalone")]
#[path = "ordinary_chat_library_recent.rs"]
mod recent;
#[cfg(feature = "standalone")]
#[path = "ordinary_startup_code_export.rs"]
mod code_export;

#[derive(Clone, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(super) struct Row {
    pub(super) id: String,
    pub(super) project_id: String,
    pub(super) updated_at: String,
    pub(super) message_id: Option<String>,
    #[serde(default)]
    message_revision: Option<String>,
    #[serde(default)]
    match_text: Option<String>,
    #[serde(default)]
    match_offset: Option<usize>,
    pub(super) title: String,
    pub(super) project_name: String,
    pub(super) snippet: String,
    pub(super) pinned: bool,
    pub(super) archived: bool,
    // Only a saved search result binds the project, task and archive state
    // for permanent removal. An overview row cannot authorize deletion.
    #[serde(default)]
    pub(super) deletion_revision: Option<String>,
}
// A queued pager action must still refer to the result page the user saw.
fn search_page_current(rendered_query: &str, current_query: &str, rendered_revision: &str,
    current_revision: &str, rendered_start: usize, current_start: usize,
    rendered_archived: bool, current_archived: bool) -> bool {
    rendered_query == current_query && rendered_revision == current_revision
        && rendered_start == current_start && rendered_archived == current_archived
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn search_pager_rejects_changed_query_revision_page_and_archive_scope() {
    assert!(search_page_current("q", "q", "r", "r", 100, 100, false, false));
    assert!(!search_page_current("q", "new", "r", "r", 100, 100, false, false));
    assert!(!search_page_current("q", "q", "r", "new", 100, 100, false, false));
    assert!(!search_page_current("q", "q", "r", "r", 100, 0, false, false));
    assert!(!search_page_current("q", "q", "r", "r", 100, 100, false, true));
}

// A project-scoped result must still belong to the selected project when its
// asynchronous search completes, even if the query and page are unchanged.
fn project_search_scope_current(scoped: bool, expected: Option<&str>, current_mode: bool, selected: Option<&str>) -> bool {
    !scoped || current_mode && expected.is_some() && expected == selected
}

#[::core::prelude::v1::test]
fn project_search_scope_rejects_a_changed_or_missing_project() {
    assert!(project_search_scope_current(true, Some("a"), true, Some("a")));
    assert!(!project_search_scope_current(true, Some("a"), true, Some("b")));
    assert!(!project_search_scope_current(true, Some("a"), true, None));
    assert!(!project_search_scope_current(true, None, true, None));
    assert!(!project_search_scope_current(true, Some("a"), false, Some("a")));
    assert!(project_search_scope_current(false, None, false, None));
}

struct RenameReview {
    target: Selection,
    active: Option<Selection>,
    proposed: String,
    sidebar: Option<(String, Option<String>)>,
}

impl RenameReview {
    fn matches(&self, row: &Row) -> bool {
        self.target.task_id.as_ref() == Some(&row.id)
            && self.target.project_id == row.project_id && !row.archived
            && self.sidebar.as_ref().is_none_or(|(title, updated)| {
                title == &row.title && updated.as_ref().is_none_or(|stamp| stamp == &row.updated_at)
            })
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn sidebar_chat_focus_rename_checks_project_task_title_and_revision() {
    let mut row = Row {
        id: "target".into(), project_id: "other".into(), updated_at: "now".into(),
        title: "Shared".into(), project_name: String::new(), snippet: String::new(),
        message_id: None, message_revision: None, match_text: None, match_offset: None,
        pinned: true, archived: false, deletion_revision: None,
    };
    let review = RenameReview {
        target: Selection { project_id: "other".into(), task_id: Some("target".into()) },
        active: Some(Selection { project_id: "here".into(), task_id: Some("current".into()) }),
        proposed: String::new(),
        sidebar: Some(("Shared".into(), Some("now".into()))),
    };
    assert!(review.matches(&row));
    row.id = "current".into();
    assert!(!review.matches(&row));
    row.id = "target".into();
    row.project_id = "here".into();
    assert!(!review.matches(&row));
    row.project_id = "other".into();
    row.title = "Changed".into();
    assert!(!review.matches(&row));
    row.title = "Shared".into();
    row.updated_at = "later".into();
    assert!(!review.matches(&row));
    row.updated_at = "now".into();
    row.archived = true;
    assert!(!review.matches(&row));
}

#[derive(Deserialize)]
struct Matches {
    items: Vec<Row>,
    total: usize,
    revision: String,
    start: usize,
    #[serde(skip)]
    query: String,
    #[serde(skip)]
    project_scope: Option<String>,
}
// Imported rows never become project Rows. Their indices only make sense
// inside the exact catalog that verified the source and message digests.
struct ImportMatches {
    query: String,
    request: u64,
    profile: Arc<OrdinaryProfile>,
    page: ImportPage,
}
enum ImportPage {
    Pending,
    Ready(Arc<SavedImports>),
    Unavailable,
}
// Directory matches have their own revision and cursor. A folder with zero
// chats is still a destination, never a chat selection or an edit target.
struct ProjectMatches {
    query: String,
    request: u64,
    profile: Arc<OrdinaryProfile>,
    pending: bool,
    page: Option<destinations::Page>,
}
pub(super) struct Library {
    #[cfg(feature = "standalone")]
    recent: recent::Recent,
    #[cfg(feature = "standalone")]
    export: code_export::ExportUi,
    visible: bool,
    filters_open: bool,
    waiting_for_query: bool,
    include_archived: bool,
    pinned_only: bool,
    current_project: bool,
    pub(super) query: Entity<InputState>,
    title: Entity<InputState>,
    _change: Vec<Subscription>,
    matches: Option<Matches>,
    imported: Option<ImportMatches>,
    projects: Option<ProjectMatches>,
    selected: Option<Row>,
    generation: u64,
    reader_sequence: u64,
    reader_pending: Option<u64>,
    removal: Option<Removal>,
    reading: Option<reader::Reading>,
    excerpt_pending: bool,
    // A successful SearchOpen closes the library before the first history load.
    // Carry the reviewed position for that one transition only.
    opening: Option<(u64, Selection, history_viewport::ReadingPosition)>,
    notice: String,
}
impl Library {
    pub(super) fn focus_search(&self, window: &mut Window, cx: &mut App) {
        self.query.read(cx).focus_handle(cx).focus(window,cx);
    }
    pub(super) fn is_open(&self) -> bool { self.visible }
    #[cfg(test)]
    pub(super) fn has_results(&self) -> bool {
        self.visible && self.matches.as_ref().is_some_and(|page| !page.items.is_empty())
    }
    pub(super) fn private_library_visible(&self) -> bool {
        self.visible && (self.excerpt_pending || self.reading.as_ref().is_some_and(reader::Reading::reviewing_excerpt))
            || self.showing_imports()
    }
    fn showing_imports(&self) -> bool {
        self.visible && self.imported.as_ref().is_some_and(|hits|
            matches!(&hits.page, ImportPage::Ready(page) if !page.items().is_empty()))
    }
    fn forget_global_results(&mut self) {
        self.projects = None;
        self.imported = None;
    }
    pub(super) fn invalidate_imports(&mut self) {
        if let Some(hits) = &mut self.imported {
            hits.page = ImportPage::Unavailable;
        }
    }
    pub(super) fn focused(&self, window:&Window, cx:&App) -> bool {
        [&self.query,&self.title].iter().any(|field|field.read(cx).focus_handle(cx).is_focused(window))
    }
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search chats and projects or paste a chat link")
                .validate(|s, _| s.encode_utf16().count() <= 200 || linked_chat(s).is_some())
        });
        let title = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Chat name")
                .validate(|s, _| s.encode_utf16().count() <= 100)
        });
        let _change = [&query, &title]
            .iter()
            .map(|f| {
                cx.subscribe_in(*f, window, |view, field, e, w, cx| {
                    if matches!(e,InputEvent::PressEnter{secondary:false,shift:false})
                        && view.section==Section::Code && view.chat_library.visible
                        && view.chat_library.removal.is_none() && field==&view.chat_library.query {
                        view.submit_library_search(view.chat_library.generation, w, cx);
                    } else if matches!(e, InputEvent::Change) {
                        if field==&view.chat_library.query && view.section==Section::Code
                            && view.chat_library.visible && view.chat_library.selected.is_none()
                            && view.chat_library.removal.is_none() && view.chat_library.reading.is_none()
                            && !view.chat_library.deleting()
                            && field.read(cx).focus_handle(cx).is_focused(w) {
                            view.queue_library_search(w,cx);
                        }
                        cx.notify();
                    }
                })
            })
            .collect();
        Self {
            #[cfg(feature = "standalone")]
            recent: Default::default(),
            #[cfg(feature = "standalone")]
            export: Default::default(),
            visible: false,
            filters_open: false,
            waiting_for_query: true,
            include_archived: false,
            pinned_only: false,
            current_project: false,
            query,
            title,
            _change,
            matches: None,
            imported: None,
            projects: None,
            selected: None,
            generation: 0,
            reader_sequence: 0,
            reader_pending: None,
            removal: None,
            reading: None,
            excerpt_pending: false,
            opening: None,
            notice: String::new(),
        }
    }
    pub(super) fn deleting(&self) -> bool {
        #[cfg(feature = "standalone")]
        if self.export.pending() { return true; }
        self.excerpt_pending || matches!(self.removal, Some(Removal::Preparing | Removal::Deleting))
    }
    pub(super) fn reader_busy(&self) -> bool { self.reader_pending.is_some() }
    fn begin_reader(&mut self) -> u64 {
        self.reader_sequence = self.reader_sequence.wrapping_add(1);
        self.reader_pending = Some(self.reader_sequence);
        self.reader_sequence
    }
    fn finish_reader(&mut self, token: u64) -> bool {
        if self.reader_pending != Some(token) { return false; }
        self.reader_pending = None;
        true
    }
    fn reset_review(&mut self) {
        self.reader_pending = None;
        #[cfg(feature = "standalone")]
        { self.recent.expanded = false; self.export.reset(); }
        self.generation = self.generation.wrapping_add(1);
        self.removal = None;
        self.reading = None;
    }
    pub(super) fn take_position(
        &mut self, selection: Option<&Selection>, message: &str,
    ) -> Option<history_viewport::ReadingPosition> {
        let (serial, owner, position) = self.opening.take()?;
        (self.generation == serial && selection == Some(&owner) && position.message_id == message)
            .then_some(position)
    }
    fn select_row(&mut self, row: Row, w: &mut Window, cx: &mut App) {
        if self.deleting() { return; }
        self.reset_review();
        self.title.update(cx, |input, cx| input.set_value(row.title.clone(), w, cx));
        self.selected = Some(row);
    }
    pub(super) fn show_row(&mut self, row: Row, w: &mut Window, cx: &mut App) {
        if self.deleting() { return; }
        self.visible = true;
        self.include_archived = row.archived;
        self.current_project = false;
        self.matches = None;
        self.forget_global_results();
        self.notice.clear();
        let query = if row.archived && row.title.encode_utf16().count() <= 200 {
            row.title.clone()
        } else {
            String::new()
        };
        self.query.update(cx, |input, cx| input.set_value(query, w, cx));
        self.select_row(row, w, cx);
    }
    pub(super) fn dismiss(&mut self) {
        if self.deleting() { return; }
        self.reset_review();
        self.visible = false;
        self.filters_open = false;
        self.selected = None;
        self.matches = None;
        self.forget_global_results();
        self.notice.clear();
    }
}
pub(super) fn linked_chat(text:&str)->Option<&str>{
    let id=text.strip_prefix("musebench://chat/")?;
    ((1..=200).contains(&id.len())&&id.bytes().all(|b|b.is_ascii_alphanumeric()||matches!(b,b'_'|b'-'))).then_some(id)
}

impl OrdinaryStartupView {
    fn open_library_target(&mut self, target: Row, w: &mut Window, cx: &mut Context<Self>) {
        self.open_library_part(target, 0, w, cx);
    }
    fn open_library_part(&mut self, target: Row, viewed_offset: usize, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy() || self.navigation.writing || target.archived || !self.chat_library.visible { return; }
        self.chat_library.opening = None;
        let owner = Selection { project_id: target.project_id.clone(), task_id: Some(target.id.clone()) };
        let pending = target.message_id.clone().map(|id| {
            let matched = target.match_offset.zip(target.match_text.clone()).filter(|(_,s)|!s.is_empty());
            let body_offset = matched.as_ref().map_or(viewed_offset, |(offset, text)| {
                let last = offset + text.chars().next().map_or(1, char::len_utf16) - 1;
                last / saved_history::BODY_UNITS * saved_history::BODY_UNITS
            });
            history_viewport::ReadingPosition { message_id: id,
                revision: target.message_revision.clone().unwrap_or_default(), body_offset, matched }
        });
        if pending.as_ref().is_some_and(|p| p.revision.is_empty()) {
            self.chat_library.notice = "This message cannot be verified. Refresh the search before opening it.".into();
            cx.notify();
            return;
        }
        self.navigate_saved(navigation::Action::SearchOpen(target), w, cx);
        if self.navigation.writing {
            let serial = self.chat_library.generation.wrapping_add(1);
            self.chat_library.opening = pending.map(|position| (serial, owner, position));
        }
    }

    fn queue_library_search(&mut self,w:&mut Window,cx:&mut Context<Self>) {
        #[cfg(feature="standalone")]
        if self.chat_library.export.reviewing() {return;}
        let query=self.chat_library.query.read(cx).value().to_string();
        let library=&mut self.chat_library;
        library.reset_review();
        library.matches=None;
        library.forget_global_results();
        library.notice.clear();
        library.waiting_for_query=true;
        if query.trim().is_empty() {return;}
        let generation=library.generation;
        cx.spawn_in(w,async move |this,cx| {
            cx.background_executor().timer(Duration::from_millis(220)).await;
            let _=this.update_in(cx, |view,w,cx| {
                let library=&view.chat_library;
                if view.section!=Section::Code || view.opening || view.closing || !library.visible
                    || library.generation!=generation || library.selected.is_some()
                    || library.query.read(cx).value().as_ref()!=query.as_str()
                    || !library.query.read(cx).focus_handle(cx).is_focused(w) {return;}
                // Automatic queries never add entries to recent searches.
                view.search_chat_page(None,0,None,true,w,cx);
            });
        }).detach();
    }

    // Only Enter and the Search button are explicit submissions. Opening the
    // library, changing filters, paging and command routing reuse search directly.
    fn submit_library_search(&mut self, generation: u64, w: &mut Window, cx: &mut Context<Self>) {
        if self.section != Section::Code || !self.chat_library.visible || self.closing
            || self.chat_library.generation != generation
            || self.chat_library.removal.is_some() || self.chat_library.reading.is_some()
        {
            return;
        }
        self.search_project_chats(w, cx);
        #[cfg(feature = "standalone")]
        if self.chat_library.generation != generation && !self.temporary_chat.open() {
            self.remember_library_search(cx);
        }
    }
    pub(super) fn search_project_chats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.chat_library.visible && self.chat_library.query.read(cx).value().trim().is_empty() {
            if self.busy() {return;}
            self.chat_library.reset_review();
            self.chat_library.visible=true;
            self.chat_library.waiting_for_query=true;
            self.chat_library.filters_open=false;
            self.chat_library.pinned_only=false;
            self.chat_library.include_archived=false;
            self.chat_library.current_project=false;
            self.chat_library.focus_search(window,cx);
            cx.notify();
            return;
        }
        self.search_chat_page(None,0,None,true,window,cx);
    }
    pub(super) fn review_chat_rename(&mut self, owner: Selection, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.search_chat_page(Some(RenameReview {
            active: Some(owner.clone()), target: owner, proposed: title, sidebar: None,
        }),0,None,false,window,cx);
    }
    pub(super) fn review_sidebar_rename(&mut self, target: Selection, title: String,
        updated: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.search_chat_page(Some(RenameReview {
            active: self.selected.clone(), target, proposed: String::new(), sidebar: Some((title, updated)),
        }),0,None,false,window,cx);
    }
    fn search_chat_page(
        &mut self, rename: Option<RenameReview>, start: usize, revision: Option<String>,
        refresh_global: bool, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.busy() || self.chat_library.query.update(cx,|f,cx| f.marked_text_range(window,cx).is_some()) {
            return;
        }
        self.chat_library.reset_review();
        let generation = self.chat_library.generation;
        self.chat_library.visible = true;
        self.chat_library.selected = None;
        self.chat_library.matches = None;
        self.chat_library.waiting_for_query = false;
        self.chat_library.notice = "Searching…".into();
        let query = self.chat_library.query.read(cx).value().to_string();
        let expected_query = query.clone();
        let archived = self.chat_library.include_archived;
        let pinned_only = self.chat_library.pinned_only;
        let linked=linked_chat(&query).map(str::to_owned);
        if self.chat_library.current_project || rename.is_some() || linked.is_some() {
            self.chat_library.forget_global_results();
        } else {
            if refresh_global || self.chat_library.imported.as_ref().is_none_or(|hits|
                hits.query != query || !Arc::ptr_eq(&hits.profile, &self.saved.profile)) {
                self.search_imported_page(query.clone(), None, cx);
            }
            if refresh_global || self.chat_library.projects.as_ref().is_none_or(|hits|
                hits.query != query || !Arc::ptr_eq(&hits.profile, &self.saved.profile)) {
                self.search_library_projects(query.clone(), 0, None, cx);
            }
        }
        let scope=if let Some(review)=&rename {Some(review.target.project_id.clone())}
            else if self.chat_library.current_project {self.selected.as_ref().map(|s|s.project_id.clone())}
            else {None};
        let scoped = self.chat_library.current_project && rename.is_none();
        if scoped && scope.is_none() {
            self.chat_library.notice = "Select a project before searching its chats.".into();
            cx.notify();
            return;
        }
        let expected_scope = scope.clone();
        let exact=rename.as_ref().and_then(|review|review.target.task_id.clone()).or(linked);
        let query=if exact.is_some(){String::new()}else{query};
        let profile = self.saved.profile.clone();
        let expected_profile = profile.clone();
        // This search is owned by the library generation. Its notice supplies
        // progress without changing the shared loading flag used by navigation.
        let search = cx.background_executor().spawn(async move {
            OrdinaryWorker::search_chat_page(
                profile,
                &query,
                archived,
                scope.as_deref(),exact.as_deref(),start,revision.as_deref(),
                pinned_only && exact.is_none(), Instant::now() + Duration::from_secs(4),
            )
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_value::<Matches>(v).ok())
        });
        cx.spawn_in(window, async move |this, cx| {
            let mut value = search.await;
            if let Some(m)=value.as_mut(){
                m.query=expected_query.clone();
                m.project_scope=if scoped {expected_scope.clone()} else {None};
            }
            let _ = this.update_in(cx, |this, window, cx| {
                if generation != this.chat_library.generation {
                    cx.notify();
                    return;
                }
                if !this.chat_library.visible || this.section != Section::Code || this.closing || this.opening
                    || !Arc::ptr_eq(&expected_profile, &this.saved.profile)
                    || this.chat_library.pinned_only != pinned_only || this.chat_library.include_archived != archived
                    || !project_search_scope_current(scoped, expected_scope.as_deref(), this.chat_library.current_project,
                        this.selected.as_ref().map(|selection| selection.project_id.as_str()))
                    || this.chat_library.query.read(cx).value().as_ref() != expected_query.as_str() {
                    this.chat_library.notice = "Search again to see results for the current text.".into();
                    cx.notify();
                    return;
                }
                this.chat_library.notice = match &value {
                    Some(m) if m.total > m.items.len() => format!(
                        "Showing {}–{} of {} chats.",
                        m.start+1,m.start+m.items.len(),
                        m.total
                    ),
                    Some(m) if m.total == 0 => "No chats found".into(),
                    Some(m) if m.total == 1 => "1 chat".into(),
                    Some(m) => format!("{} chats", m.total),
                    None => "The results changed or could not be read. Search again or select a smaller project.".into(),
                };
                if let Some(review) = rename {
                    // Titles and snippets may repeat. Only a fresh row for the
                    // same project and chat can supply a rename revision.
                    let row = value.as_ref().and_then(|results| results.items.iter().find(|r| review.matches(r)));
                    if let Some(row) = row.filter(|_| this.selected == review.active
                        && (review.sidebar.is_none() || this.saved.sidebar.active == review.active)
                        && this.section == Section::Code && !this.closing)
                    {
                        let title = if review.proposed.is_empty() { row.title.clone() } else { review.proposed };
                        this.chat_library.title.update(cx, |input, cx| {
                            input.set_value(title, window, cx);
                            input.focus(window, cx);
                        });
                        this.chat_library.selected = Some(row.clone());
                        this.keyboard.rename_anchor.scroll_to(window, cx);
                        this.chat_library.notice = "Review the name and choose Rename chat to apply it.".into();
                    } else {
                        this.chat_library.notice = "The chat changed or could not be matched. Refresh and try again.".into();
                    }
                }
                this.chat_library.matches = value;
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn render_chat_library(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_2().child(
            Button::new("ordinary.saved.library")
                .ghost()
                .icon(if self.chat_library.visible { ShellIcon::X } else { ShellIcon::Search })
                .label(if self.chat_library.visible { "Close chat search" } else { "Find and organize chats" })
                .on_activate(
                    busy,
                    cx.listener(|this, _, w, cx| {
                        if this.chat_library.visible {
                            this.chat_library.dismiss();
                            cx.notify();
                        } else {
                            this.search_project_chats(w, cx);
                        }
                    }),
                ),
        );
        if !self.chat_library.visible {
            return panel;
        }
        // Keep the close action in the same group as the library heading.
        // Review panels also use this header when they replace the results.
        panel = div().w_full().min_w_0().rounded_xl().border_1()
            .border_color(cx.theme().border).bg(cx.theme().popover).p_3()
            .flex().flex_col().gap_3()
            .child(div().id("ordinary.saved.library.header").role(Role::Group).aria_label("Chat library")
                .flex().items_center().justify_between().gap_2()
                .child(div().id("ordinary.saved.library.heading").role(Role::Heading)
                    .font_weight(FontWeight::SEMIBOLD).text_size(px(16.)).child("Search chats"))
                .child(Button::new("ordinary.saved.library")
                    .ghost().icon(ShellIcon::X).accessibility_label("Close chat search").tooltip("Close chat search")
                    .on_activate(busy, cx.listener(|view, _, _, cx| {
                        if view.chat_library.visible {
                            view.chat_library.dismiss();
                            cx.notify();
                        }
                    }))));
        #[cfg(feature = "standalone")]
        if self.chat_library.export.reviewing() { return self.code_export_panel(panel, busy, cx); }
        if let Some(stage) = self.chat_library.removal.as_ref() {
            return self.removal_panel(panel, stage, cx);
        }
        if let Some(reading) = &self.chat_library.reading {
            return reading.render(self, panel, busy, cx);
        }
        let generation = self.chat_library.generation;
        panel = panel
            .child(div().flex().flex_wrap().items_center().gap_2()
                .child(div().flex_1().min_w_0().child(Input::new(&self.chat_library.query).w_full()
                    .aria_label(if self.chat_library.current_project {
                        "Search this project's chats"
                    } else {
                        "Search projects, chats and imported conversations"
                    })))
                .child(Button::new("ordinary.saved.search").ghost().icon(ShellIcon::Search)
                    .accessibility_label("Search").tooltip("Search · Enter")
                    .on_activate(busy, cx.listener(move |this, _, w, cx|
                        this.submit_library_search(generation, w, cx))))
                .child(Button::new("ordinary.saved.search-options").ghost()
                    .label(if self.chat_library.filters_open {"Hide filters"}
                        else if self.chat_library.include_archived || self.chat_library.pinned_only || self.chat_library.current_project {"Filters •"}
                        else {"Filters"})
                    .on_activate(busy,cx.listener(move |view,_,_,cx|{
                        if view.chat_library.visible && view.chat_library.generation==generation {
                            view.chat_library.filters_open=!view.chat_library.filters_open;
                            cx.notify();
                        }
                    }))));
        if self.chat_library.filters_open {
            panel = panel.child(div().flex().flex_col().gap_1()
                    .child(div().flex().flex_wrap().items_center().gap_1()
                    .child(Button::new("ordinary.saved.search-scope")
                        .ghost()
                        .label(if self.chat_library.current_project {"Search all projects"}else{"Only this project"})
                        .on_activate(busy || self.selected.is_none() && !self.chat_library.current_project,
                            cx.listener(move |v,_,w,cx|{
                                if v.chat_library.generation != generation || v.section != Section::Code || v.busy()
                                    || v.chat_library.query.update(cx, |f,cx| f.marked_text_range(w,cx).is_some())
                                { return; }
                                v.chat_library.current_project = !v.chat_library.current_project;
                                v.search_project_chats(w,cx);
                            })))
                    .child(Button::new("ordinary.saved.search-pinned")
                        .ghost()
                        .label(if self.chat_library.pinned_only { "Show all project chats" } else { "Only pinned project chats" })
                        .on_activate(busy, cx.listener(move |this, _, w, cx| {
                            if this.chat_library.generation != generation || this.section != Section::Code || this.busy()
                                || this.chat_library.query.update(cx, |f,cx| f.marked_text_range(w,cx).is_some()) { return; }
                            this.chat_library.pinned_only = !this.chat_library.pinned_only;
                            this.search_chat_page(None, 0, None, false, w, cx);
                        })))
                    .child(
                        Button::new("ordinary.saved.search-archived")
                            .ghost()
                            .label(if self.chat_library.include_archived {
                                "Hide archived chats"
                            } else {
                                "Include archived chats"
                            })
                            .on_activate(
                                busy,
                                cx.listener(move |this, _, w, cx| {
                                    if this.chat_library.generation != generation || this.section != Section::Code || this.busy()
                                        || this.chat_library.query.update(cx, |f,cx| f.marked_text_range(w,cx).is_some())
                                    { return; }
                                    this.chat_library.include_archived =
                                        !this.chat_library.include_archived;
                                    // Archive scope only affects the chat cursor.
                                    this.search_chat_page(None,0,None,false,w,cx);
                                }),
                            ),
                    )),
            );
        #[cfg(feature = "standalone")]
        { panel = self.render_recent_searches(panel, busy, cx); panel = self.code_export_button(panel, busy, cx); }
        }
        if self.chat_library.waiting_for_query && self.chat_library.selected.is_none() {
            return panel;
        }
        panel = panel.child(div().flex().items_center().justify_between().gap_2()
            .child(div().id("ordinary.saved.search-projects").role(Role::Heading)
                .font_weight(FontWeight::SEMIBOLD).text_size(px(15.))
                .aria_label(if self.chat_library.selected.is_some() { "Chat details" } else { "Project chats" })
                .child(if self.chat_library.selected.is_some() { "Chat details" } else { "Chats" }))
            .child(div().min_w_0().id("ordinary.saved.search-notice").role(Role::Status)
                .text_size(px(12.)).text_color(cx.theme().muted_foreground)
                .aria_label(self.chat_library.notice.clone())
                .child(self.chat_library.notice.clone())));
        if self.chat_library.matches.as_ref().is_some_and(|page| page.project_scope.as_deref().is_some_and(|scope|
            !project_search_scope_current(true, Some(scope), self.chat_library.current_project,
                self.selected.as_ref().map(|selection|selection.project_id.as_str())))) {
            return panel.child("The selected project changed. Search again to see its chats.");
        }
        if let Some(row) = self.chat_library.selected.clone() {
            let mut details = div().rounded_lg().border_1().border_color(cx.theme().border)
                .bg(cx.theme().background).p_3().flex().flex_col().gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(row.title.clone()))
                .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                    .child(row.project_name.clone()));
            if row.archived {
                details = details.child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                    .child(format!("Archived · Last updated {}", row.updated_at)));
            } else if row.pinned {
                details = details.child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child("Pinned"));
            }
            if !row.snippet.is_empty() && row.snippet != row.title && row.snippet != row.project_name {
                details = details.child(div().pt_1().text_size(px(13.)).child(row.snippet.clone()));
            }
            panel = panel.child(details);
            let mut buttons = div().flex().flex_wrap().gap_2();
            let read = row.clone();
            let label = if row.message_id.is_some() { "Read matching message" }
                else if row.archived { "Read archived chat" } else { "Read chat and links" };
            buttons = buttons.child(Button::new("ordinary.saved.search-read").label(label)
                .on_activate(busy, cx.listener(move |view, _, w, cx| {
                    if view.chat_library.generation == generation {
                        view.read_library_result(read.clone(), w, cx);
                    }
                })));
            let paged = row.clone();
            buttons = buttons.child(Button::new("ordinary.saved.search-read-page")
                .label(if row.message_id.is_some() { "Read match and nearby messages" } else { "Read saved messages one at a time" })
                .on_activate(busy, cx.listener(move |view, _, w, cx| {
                    if view.chat_library.generation == generation {
                        view.read_library_message_page(paged.clone(), w, cx);
                    }
                })));
            if !row.archived {
                let linked=row.clone();
                buttons=buttons.child(Button::new("ordinary.saved.search-related").label("Review fork or side chat").on_activate(
                    busy || self.local_cli.connected_muse(),cx.listener(move |this,_,w,cx|this.load_related_chats(Some(linked.clone()),w,cx))));
                let target = row.clone();
                buttons = buttons.child(
                    Button::new("ordinary.saved.search-open")
                        .label("Open chat")
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, w, cx| {
                                if generation == this.chat_library.generation {
                                    this.open_library_target(target.clone(), w, cx);
                                }
                            }),
                        ),
                );
            }
            panel = panel.child(div().flex().flex_col().gap_1()
                .child(div().text_size(px(12.)).text_color(cx.theme().muted_foreground).child("Read and open"))
                .child(buttons));
            let mut buttons = div().flex().flex_wrap().gap_2();
            let title = self.chat_library.title.read(cx).value().to_string();
            let mut commands = vec![(
                "ordinary.task.rename",
                "Rename chat",
                SavedChatChange::Rename(title.clone()),
                title.trim().is_empty() || title == row.title,
            )];
            if !row.archived {
                commands.push((
                    "ordinary.task.pin",
                    if row.pinned { "Unpin chat" } else { "Pin chat" },
                    SavedChatChange::Pin(!row.pinned),
                    false,
                ));
            }
            commands.push((
                "ordinary.task.archive",
                if row.archived {
                    "Restore chat"
                } else {
                    "Archive chat"
                },
                SavedChatChange::Archive(!row.archived),
                false,
            ));
            for (id, label, change, disable) in commands {
                let target = row.clone();
                buttons = buttons.child(Button::new(id).label(label).on_activate(
                    busy || disable,
                    cx.listener(move |this, _, w, cx| {
                        this.navigate_saved(
                            navigation::Action::EditChat(target.clone(), change.clone()),
                            w,
                            cx,
                        );
                    }),
                ));
            }
            panel = panel
                .child(div().border_t_1().border_color(cx.theme().border).pt_3().flex().flex_col().gap_1()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child("Manage chat"))
                    .child(div().id("ordinary.saved.rename.anchor")
                    .anchor_scroll(Some(self.keyboard.rename_anchor.clone()))
                    .child(Input::new(&self.chat_library.title).w_full().aria_label("Chat name")))
                    .child(buttons));
            if row.archived || cfg!(feature = "standalone") {
                panel = self.chat_removal_options(panel, &row, cx);
            } else {
                panel = panel.child("Archive a chat before reviewing it for permanent deletion.");
            }
            let has_results = self.chat_library.matches.is_some();
            return panel.child(
                    Button::new("ordinary.saved.search-back")
                        .label(if has_results { "Back to results" } else { "Close chat options" })
                        .on_activate(
                            busy,
                            cx.listener(move |this, _, _, cx| {
                                if this.chat_library.generation != generation || this.chat_library.deleting() { return; }
                                if has_results {
                                    this.chat_library.reset_review();
                                    this.chat_library.selected = None;
                                } else {
                                    this.chat_library.dismiss();
                                }
                                cx.notify();
                            }),
                        ),
                );
        }
        if let Some(items) = &self.chat_library.matches {
            if self.chat_library.query.read(cx).value().as_ref()!=items.query.as_str(){
                return panel.child("Press Enter to search the new text.");
            }
            if items.total>items.items.len() {
                let end=items.start+items.items.len();
                let mut pager=div().flex().flex_wrap().gap_2();
                for (id,label,start,disabled) in [
                    ("ordinary.search.previous","Previous results",items.start.saturating_sub(100),items.start==0),
                    ("ordinary.search.next","Next results",end,end>=items.total)
                ] {
                    let revision=items.revision.clone();
                    let rendered_query=items.query.clone(); let rendered_start=items.start;
                    let archived=self.chat_library.include_archived; let pinned=self.chat_library.pinned_only; let selected=self.selected.clone();
                    let profile=Arc::downgrade(&self.saved.profile); let owner_generation=self.saved.generation.clone();
                    pager=pager.child(Button::new(id).label(label).on_activate(busy||disabled,
                        cx.listener(move|view,_,w,cx|{
                            if generation!=view.chat_library.generation || view.section!=Section::Code
                                || !view.chat_library.visible || view.selected!=selected || view.chat_library.pinned_only!=pinned
                                || !profile.ptr_eq(&Arc::downgrade(&view.saved.profile)) || view.saved.generation!=owner_generation
                                || !w.is_visible() || !w.is_window_active()
                                || view.chat_library.query.update(cx,|field,cx|field.marked_text_range(w,cx).is_some()) { return; }
                            let current_query=view.chat_library.query.read(cx).value();
                            if !view.chat_library.matches.as_ref().is_some_and(|page| search_page_current(
                                &rendered_query, current_query.as_ref(), &revision, &page.revision,
                                rendered_start, page.start, archived, view.chat_library.include_archived)) { return; }
                            view.search_chat_page(None,start,Some(revision.clone()),false,w,cx);
                        })));
                }
                panel=panel.child(pager);
            }
            let mut rows = div()
                .id("ordinary.saved.search-results")
                .role(Role::Group).aria_label("Project chat search results")
                .max_h(px(300.))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_1();
            for (i, row) in items.items.iter().enumerate() {
                let row = row.clone();
                let project_scope = items.project_scope.clone();
                let rendered_query = items.query.clone();
                let revision = items.revision.clone();
                let rendered_start = items.start;
                let archived = self.chat_library.include_archived;
                let pinned = self.chat_library.pinned_only;
                let selected = self.selected.clone();
                let profile = Arc::downgrade(&self.saved.profile);
                let owner_generation = self.saved.generation.clone();
                let mut label = format!("{} · {}", row.project_name, row.title);
                if row.archived {
                    label.push_str(&format!(" (archived) · {}", row.updated_at));
                } else if row.pinned {
                    label.push_str(" (pinned)");
                }
                let title = row.title.clone();
                let mut metadata = row.project_name.clone();
                if row.archived { metadata.push_str(" · Archived"); }
                else if row.pinned { metadata.push_str(" · Pinned"); }
                let snippet = row.message_id.as_ref().map(|_| row.snippet.clone()).filter(|s| !s.is_empty());
                let text = div().flex_1().min_w_0().flex().flex_col()
                    .child(div().truncate().text_size(px(14.)).font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().truncate().text_size(px(12.)).text_color(cx.theme().muted_foreground)
                        .child(match snippet {
                            Some(preview) => format!("{metadata}  ·  {preview}"),
                            None => metadata,
                        }));
                let archived_row = row.archived;
                let icon = if row.pinned { ShellIcon::Pin } else { ShellIcon::MessageSquare };
                // Both controls must validate the exact result and scope that were rendered.
                let activate = move |this: &mut Self, manage: bool, w: &mut Window, cx: &mut Context<Self>| {
                    if this.chat_library.generation != generation || this.busy()
                        || this.section != Section::Code || !this.chat_library.visible
                        || this.selected != selected || this.chat_library.pinned_only != pinned
                        || !profile.ptr_eq(&Arc::downgrade(&this.saved.profile))
                        || this.saved.generation != owner_generation
                        || !w.is_visible() || !w.is_window_active()
                        || this.chat_library.query.update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
                        || !project_search_scope_current(project_scope.is_some(), project_scope.as_deref(),
                            this.chat_library.current_project,
                            this.selected.as_ref().map(|selection|selection.project_id.as_str())) { return; }
                    let current_query = this.chat_library.query.read(cx).value();
                    if !this.chat_library.matches.as_ref().is_some_and(|page|
                        page.query == rendered_query && page.project_scope == project_scope
                            && page.items.get(i) == Some(&row)
                            && search_page_current(&rendered_query, current_query.as_ref(), &revision,
                                &page.revision, rendered_start, page.start,
                                archived, this.chat_library.include_archived)) { return; }
                    if manage || row.archived {
                        this.chat_library.select_row(row.clone(), w, cx);
                    } else {
                        this.open_library_target(row.clone(), w, cx);
                    }
                    cx.notify();
                };
                let open = activate.clone();
                let action = if archived_row { "Review archived chat" } else { "Open chat" };
                let mut result = div().w_full().min_w_0().flex_none().flex().items_center().gap_1()
                    .child(div().flex_1().min_w_0().child(Button::new(("ordinary.saved.search-result", i))
                        .ghost().w_full().h(px(52.)).rounded_lg().justify_start()
                        .child(div().w_full().min_w_0().flex().items_center().gap_3()
                            .child(Icon::new(icon).size(px(16.)).text_color(cx.theme().muted_foreground))
                            .child(text))
                        .accessibility_label(format!("{action} · {label}"))
                        .on_activate(busy, cx.listener(move |this, _, w, cx| open(this, false, w, cx)))));
                if !archived_row {
                    result = result.child(Button::new(("ordinary.saved.search-manage", i))
                        .ghost().compact().icon(ShellIcon::Ellipsis)
                        .tooltip("Chat options").accessibility_label(format!("Chat options · {label}"))
                        .on_activate(busy, cx.listener(move |this, _, w, cx| activate(this, true, w, cx))));
                }
                rows = rows.child(result);
            }
            panel = panel.child(rows);
        }
        let panel = self.render_import_matches(panel, busy, cx);
        self.render_library_projects(panel, busy, cx)
    }

    fn search_library_projects(
        &mut self, query: String, start: usize, revision: Option<String>, cx: &mut Context<Self>,
    ) {
        let request = self.chat_library.generation;
        let profile = self.saved.profile.clone();
        self.chat_library.projects = Some(ProjectMatches {
            query: query.clone(), request, profile: profile.clone(), pending: true, page: None,
        });
        let job = cx.background_executor().spawn(async move {
            destinations::Page::read(profile, &query, start, revision.as_deref())
        });
        cx.spawn(async move |this, cx| {
            let page = job.await;
            let _ = this.update(cx, |view, cx| {
                let Some(hits) = &mut view.chat_library.projects else { return };
                if hits.request != request || !hits.pending || view.closing
                    || !Arc::ptr_eq(&hits.profile, &view.saved.profile) { return; }
                hits.pending = false;
                hits.page = page;
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn library_projects_current(
        &self, generation: u64, request: u64, w: &mut Window, cx: &mut Context<Self>,
    ) -> bool {
        let library = &self.chat_library;
        self.section == Section::Code && !self.closing && !self.opening && !self.busy()
            && !self.navigation.writing && !self.has_full_view() && library.visible
            && !library.current_project && library.generation == generation
            && library.selected.is_none() && library.reading.is_none() && library.removal.is_none()
            && library.projects.as_ref().is_some_and(|hits| {
                hits.request == request && !hits.pending && hits.page.is_some()
                    && Arc::ptr_eq(&hits.profile, &self.saved.profile)
                    && library.query.read(cx).value().as_ref() == hits.query.as_str()
            })
            && !library.query.update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
    }

    fn render_library_projects(&self, mut panel: Div, busy: bool, cx: &mut Context<Self>) -> Div {
        let library = &self.chat_library;
        let Some(hits) = &library.projects else { return panel };
        if library.current_project || !Arc::ptr_eq(&hits.profile, &self.saved.profile)
            || library.query.read(cx).value().as_ref() != hits.query.as_str() {
            return panel;
        }
        let generation = library.generation;
        let request = hits.request;
        if hits.page.as_ref().is_some_and(|page| page.total == 0) { return panel; }
        let heading = "Projects";
        panel = panel.child(div().id("ordinary.saved.folders.heading").role(Role::Heading)
            .font_weight(FontWeight::SEMIBOLD).text_size(px(15.))
            .border_t_1().border_color(cx.theme().border).pt_3()
            .aria_label(heading).child(heading));
        let Some(page) = &hits.page else {
            let status = if hits.pending { "Searching projects…" }
                else { "The project list changed or could not be read. Search again to refresh it." };
            return panel.child(div().id("ordinary.saved.folders.status").role(Role::Status)
                .aria_label(status).child(status));
        };
        let end = page.start + page.projects.len();
        if page.total > page.projects.len() {
            let mut pager = div().flex().flex_wrap().gap_2()
                .child(format!("{}–{end} of {} projects", page.start + 1, page.total));
            for (id, label, start, disabled) in [
                ("ordinary.saved.folders.previous", "Previous projects",
                    page.start.saturating_sub(destinations::Page::SIZE), page.start == 0),
                ("ordinary.saved.folders.next", "Next projects", end, end >= page.total),
            ] {
                let revision = page.revision.clone();
                pager = pager.child(Button::new(id).label(label).on_activate(busy || disabled,
                    cx.listener(move |view, _, w, cx| {
                        if disabled || !view.library_projects_current(generation, request, w, cx) { return; }
                        let query = view.chat_library.query.read(cx).value().to_string();
                        view.chat_library.reset_review();
                        view.search_library_projects(query, start, Some(revision.clone()), cx);
                    })));
            }
            panel = panel.child(pager);
        }
        let mut rows = div().id("ordinary.saved.folders.results").max_h(px(160.))
            .role(Role::Group).aria_label("Project search results")
            .overflow_y_scroll().flex().flex_col().gap_1();
        for (index, project) in page.projects.iter().enumerate() {
            let id = project.id.clone();
            let label = project.label();
            rows = rows.child(Button::new(("ordinary.saved.folders.open", index))
                .ghost().w_full().h(px(40.)).rounded_lg().justify_start()
                .accessibility_label(format!("Open project · {label}"))
                .child(div().w_full().min_w_0().flex().items_center().gap_3()
                    .child(Icon::new(ShellIcon::Folder).size(px(16.)).text_color(cx.theme().muted_foreground))
                    .child(div().flex_1().min_w_0().truncate().child(label)))
                .on_activate(busy, cx.listener(move |view, _, w, cx| {
                    if view.library_projects_current(generation, request, w, cx)
                        && view.open_project_overview(id.clone(), w, cx) {
                        view.chat_library.dismiss();
                    }
                })));
        }
        panel.child(rows)
    }
}
