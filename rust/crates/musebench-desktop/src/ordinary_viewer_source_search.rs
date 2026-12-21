// In-memory search belongs to one explicitly opened project browser. A message
// link or a file chosen in Windows never acquires a project search capability.
use gpui_kit::component::{Selectable, input::{Input, InputEvent, InputState}};
use musebench_platform::ordinary_profile::{ProjectSourceHit, ProjectSourceMode, ProjectSourcePage};
use super::super::tool_activity::SourceOperation;

include!("ordinary_viewer_source_work.rs");
include!("ordinary_viewer_source_results.rs");

const SOURCE_PAGE: usize = 10;
struct SourceSearch {
    owner: Selection,
    query: Entity<InputState>,
    path_filter: Entity<InputState>,
    run_focus: FocusHandle,
    cancel_focus: FocusHandle,
    _filter_edits: Subscription,
    last_query: String,
    _edits: Subscription,
    _keys: Subscription,
    mode: ProjectSourceMode,
    link_origin: Option<(String, String)>,
    position: Option<ProjectSourceHit>,
    operation: Option<SourceOperation>,
    case_sensitive: bool,
    expanded: bool,
    generation: u64,
    job: Option<Arc<AtomicBool>>,
    result: Option<ProjectSourcePage>,
    elapsed: Duration,
    cursor: usize,
    preview: Option<usize>,
}

impl Drop for SourceSearch {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.store(true, Ordering::Release);
        }
    }
}

impl SourceSearch {
    fn new(owner: Selection, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| InputState::new(w, cx)
            .placeholder("Search text or a symbol")
            .validate(|s, _| s.encode_utf16().take(1001).count() <= 1000 && !s.chars().any(char::is_control)));
        let edits = cx.subscribe_in(&query, w, |this, field, event, _, cx| {
            if !matches!(event, InputEvent::Change) { return; }
            let Some(v) = this.document_viewer.as_mut().filter(|v| v.snapshot.is_none()) else { return };
            let Some(s) = v.project.as_mut().and_then(|b| b.search.as_mut())
                .filter(|s| s.query.entity_id() == field.entity_id()) else { return };
            let value = field.read(cx).value().to_string();
            if s.last_query == value { return; }
            s.last_query = value;
            s.position = None;
            s.clear();
            if s.expanded && !v.pending { v.notice.clear(); }
            cx.notify();
        });
        let path_filter=cx.new(|cx| InputState::new(w,cx)
            .placeholder("Filter paths, for example src/ or .tsx")
            .validate(|s,_|s.encode_utf16().take(161).count()<=160 && !s.chars().any(char::is_control)));
        let filter_edits=cx.subscribe_in(&path_filter,w,|this,field,event,_,cx|{
            if !matches!(event,InputEvent::Change){return;}
            let Some(v)=this.document_viewer.as_mut().filter(|v|v.snapshot.is_none()) else{return;};
            let Some(s)=v.project.as_mut().and_then(|b|b.search.as_mut())
                .filter(|s|s.path_filter.entity_id()==field.entity_id()) else{return;};
            s.clear();
            if !v.pending {v.notice.clear();}
            cx.notify();
        });
        let filter_focus=path_filter.read(cx).focus_handle(cx);
        let target = cx.weak_entity();
        let focus = query.read(cx).focus_handle(cx);
        let window_id = w.window_handle().window_id();
        let keys = cx.intercept_keystrokes(move |event, w, cx| {
            if w.window_handle().window_id() != window_id || (!focus.is_focused(w) && !filter_focus.is_focused(w))
                || event.input_preference != InputPreference::KeyBindings
                || !matches!(event.keystroke.key.as_str(), "enter" | "escape" | "up" | "down" | "pageup" | "pagedown")
                || super::super::shortcuts::native_composition()
            {
                return;
            }
            let _ = target.update(cx, |this, cx| {
                if this.source_search_key(&event.keystroke, w, cx) {
                    w.prevent_default();
                    cx.stop_propagation();
                }
            });
        });
        Self {
            owner, query, path_filter, run_focus: cx.focus_handle(), cancel_focus: cx.focus_handle(), _filter_edits:filter_edits, last_query: String::new(), _edits: edits, _keys: keys, mode: ProjectSourceMode::Literal,
            link_origin: None, position: None, operation: None,
            case_sensitive: false, expanded: false, generation: 0, job: None,
            result: None, elapsed: Duration::ZERO, cursor: 0, preview: None,
        }
    }
    fn clear(&mut self) {
        if let Some(job) = &self.job {
            job.store(true, Ordering::Release);
        }
        self.result = None;
        self.cursor = 0;
        self.generation = self.generation.wrapping_add(1);
    }
    fn hits(&self) -> &[ProjectSourceHit] {
        self.result.as_ref().map_or(&[], |page| page.hits.as_slice())
    }
    fn selected(&self, action: SourceAction) -> bool {
        match action {
            SourceAction::Mode(mode) => mode == self.mode,
            SourceAction::Case => self.mode != ProjectSourceMode::ScriptSymbols && (self.mode.script() || self.case_sensitive),
            SourceAction::Navigate(op) => self.operation == Some(op),
            SourceAction::Open(index) => self.preview.is_none() && self.cursor == index,
            _ => false,
        }
    }
}

impl Browser {
    pub(super) fn returning_to_results(&self) -> bool {
        self.search.as_ref().is_some_and(|s| s.expanded && s.preview.is_some())
    }
}

#[derive(Clone, Copy)]
enum SourceAction {
    Toggle,
    Mode(ProjectSourceMode),
    Case,
    Run,
    Cancel,
    Select(usize),
    Open(usize),
    Copy(usize),
    Navigate(SourceOperation),
    FromSelection(ProjectSourceMode, u64, Option<SourceOperation>),
}
fn source_location(hit: &ProjectSourceHit) -> String {
    format!("{}:{}:{}", hit.path, hit.line, hit.column)
}
fn source_identifier(term: &str) -> bool {
    !term.is_empty() && term.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$')
        && !term.chars().next().is_some_and(char::is_numeric)
}
fn valid_source_name(mode: ProjectSourceMode, term: &str) -> bool {
    source_identifier(term) || (mode == ProjectSourceMode::ScriptLinks
        && term.split_once('.').is_some_and(|(object, member)| {
            source_identifier(object) && source_identifier(member)
        }))
}

impl OrdinaryStartupView {
    pub(in super::super) fn open_source_operation(&mut self, operation: Option<SourceOperation>, name: &str,
        w: &mut Window, cx: &mut Context<Self>) {
        if self.document_viewer.is_some() { return; }
        self.open_source_search(w, cx);
        let Some(search) = self.document_viewer.as_mut().and_then(|v| v.project.as_mut())
            .filter(|browser| !browser.from_message).and_then(|browser| browser.search.as_mut())
            else { return };
        search.mode = if name == "syntax_diagnostics" { ProjectSourceMode::ScriptDiagnostics }
            else if name == "document_symbols" { ProjectSourceMode::ScriptOutline }
            else if operation.is_some() { ProjectSourceMode::ScriptIdentifier }
            else { ProjectSourceMode::ScriptSymbols };
        search.operation = operation;
        cx.notify();
    }

    fn source_from_selection(&mut self, mode: ProjectSourceMode, stamp: u64, operation: Option<SourceOperation>, serial: u64,
        generation: u64, w: &mut Window, cx: &mut Context<Self>)
    {
        let Some(v) = self.document_viewer.as_mut().filter(|v| v.serial == serial && !v.saving
            && !v.pending && !v.refreshing && v.live.load(Ordering::Acquire)) else { return };
        let Some(doc) = v.snapshot.as_ref().filter(|d| d.stamp == stamp
            && (matches!(d.content, Content::Text(_)) || v.show_source && matches!(d.content, Content::Html(_))))
            else { return };
        let Some(b) = v.project.as_ref().filter(|b| !b.from_message && b.owner.is_some() && b.page.is_some())
            else { return };
        if !b.search.as_ref().is_some_and(|s| s.generation == generation && s.job.is_none()
            && self.selected.as_ref() == Some(&s.owner)) || v.comments.active || !v.comments.rows.is_empty()
            || v.comments.writing || v.comments.capturing || v.comments.speech_busy() { return; }
        let term = if v.reading.visible(v, doc) {
            v.reading.quote(v, cx)
        } else {
            v.selection.quote(doc.stamp, v.show_source, cx)
        };
        let Some(term) = term.filter(|s| !s.trim().is_empty() && !s.chars().any(char::is_control)
            && s.encode_utf16().take(101).count() <= 100) else {
            v.notice = "Select a short piece of text on one line, up to 100 UTF-16 units.".into();
            cx.notify();
            return;
        };
        if mode != ProjectSourceMode::Literal && !valid_source_name(mode, &term) {
            v.notice = if mode == ProjectSourceMode::ScriptLinks {
                "Select a name or a namespace member such as Tools.format."
            } else {
                "Select a single identifier to look up its definition or occurrences."
            }.into();
            cx.notify();
            return;
        }
        let link_origin = if mode == ProjectSourceMode::ScriptLinks {
            let Some(search) = b.search.as_ref() else { return };
            let path = if let Some(index) = search.preview {
                let Some(hit) = search.hits().get(index).filter(|h| h.hash == doc.sha) else {
                    v.notice = SOURCE_CHANGED.into();
                    cx.notify();
                    return;
                };
                hit.path.clone()
            } else {
                let Some(page) = b.page.as_ref() else { return };
                if page.breadcrumb.is_empty() { doc.name.clone() }
                else { format!("{}/{}", page.breadcrumb, doc.name) }
            };
            Some((path, doc.sha.clone()))
        } else { None };
        Self::leave_project_preview(v, w, cx);
        let Some(s) = v.project.as_mut().and_then(|b| b.search.as_mut()) else { return };
        s.expanded = true;
        s.mode = mode;
        s.link_origin = link_origin;
        s.position = None;
        s.operation = operation;
        s.last_query = term.clone();
        s.query.update(cx, |input, cx| input.set_value(term, w, cx));
        let generation = s.generation;
        self.source_action(serial, generation, SourceAction::Run, w, cx);
    }

    pub(super) fn source_search_key(&mut self, key: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(v) = self.document_viewer.as_ref().filter(|v| v.snapshot.is_none()) else { return false };
        let Some(b) = v.project.as_ref().filter(|b| b.owner.is_some() && b.page.is_some() && !b.from_message)
            else { return false };
        let Some(s) = b.search.as_ref() else { return false };
        let m = &key.modifiers;
        if m.alt || m.platform || self.closing || self.section != Section::Code
            || self.selected.as_ref() != Some(&s.owner) || self.selected != self.saved.sidebar.active
        {
            return false;
        }
        let action = if m.control && m.shift && key.key == "f" {
            if super::super::shortcuts::native_composition()
                || s.query.update(cx, |field, cx| field.marked_text_range(w, cx).is_some())
                || s.path_filter.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) { return false; }
            if s.expanded {
                s.query.read(cx).focus_handle(cx).focus(w, cx);
                return true;
            }
            SourceAction::Toggle
        } else {
            if m.control || m.shift || !s.expanded
                || !matches!(key.key.as_str(), "enter" | "escape" | "up" | "down" | "pageup" | "pagedown")
            {
                return false;
            }
            let in_query = s.query.read(cx).focus_handle(cx).is_focused(w);
            let in_filter = s.path_filter.read(cx).focus_handle(cx).is_focused(w);
            if in_filter && (super::super::shortcuts::native_composition()
                || s.path_filter.update(cx, |field,cx|field.marked_text_range(w,cx).is_some())){
                return key.key=="escape";
            }
            if in_query && (super::super::shortcuts::native_composition()
                || s.query.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()))
            {
                // Let the native editor finish composition without passing an
                // unconsumed Escape to the enclosing viewer's close shortcut.
                return key.key == "escape";
            }
            let last = s.hits().len().saturating_sub(1);
            match key.key.as_str() {
                "escape" if s.job.is_some() => SourceAction::Cancel,
                "escape" => SourceAction::Toggle,
                "enter" if in_filter => SourceAction::Run,
                _ if !in_query && !v.focus.is_focused(w) => return false,
                "enter" if s.hits().is_empty() => SourceAction::Run,
                "enter" => SourceAction::Open(s.cursor),
                "up" => SourceAction::Select(s.cursor.saturating_sub(1)),
                "down" => SourceAction::Select((s.cursor + 1).min(last)),
                "pageup" => SourceAction::Select(s.cursor.saturating_sub(SOURCE_PAGE)),
                "pagedown" => SourceAction::Select((s.cursor + SOURCE_PAGE).min(last)),
                _ => return false,
            }
        };
        self.source_action(v.serial, s.generation, action, w, cx);
        true
    }

    fn source_action(&mut self, serial: u64, generation: u64, action: SourceAction,
        w: &mut Window, cx: &mut Context<Self>)
    {
        if self.closing || self.section != Section::Code || self.selected != self.saved.sidebar.active { return; }
        if let SourceAction::FromSelection(mode, stamp, operation) = action {
            self.source_from_selection(mode, stamp, operation, serial, generation, w, cx);
            return;
        }
        let Some(v) = self.document_viewer.as_mut().filter(|v| v.serial == serial && !v.saving
            && !v.refreshing && v.live.load(Ordering::Acquire)) else { return };
        if v.project.as_ref().is_some_and(|b| b.linking_backup()
            || b.protected.as_ref().is_some_and(|p| p.ticket.is_some())) { return; }
        if matches!(action, SourceAction::Navigate(_)) && v.snapshot.is_some() {
            let Some(browser) = v.project.as_ref().filter(|b| !b.from_message && b.suspended.is_some()
                && b.owner.is_some() && b.page.is_some()) else { return };
            let Some(search) = browser.search.as_ref().filter(|s| s.expanded && s.generation == generation
                && s.preview == Some(s.cursor) && self.selected.as_ref() == Some(&s.owner)
                && s.job.is_none() && matches!(s.mode, ProjectSourceMode::ScriptIdentifier | ProjectSourceMode::ScriptDeclaration | ProjectSourceMode::ScriptOutline | ProjectSourceMode::ScriptSymbols))
                else { return };
            if v.pending || v.comments.active || !v.comments.rows.is_empty() || v.comments.writing
                || v.comments.capturing || v.comments.speech_busy()
                || !search.hits().get(search.cursor).is_some_and(|hit|
                    v.snapshot.as_ref().is_some_and(|doc| doc.sha == hit.hash)) { return; }
            Self::leave_project_preview(v, w, cx);
            let Some(next) = v.project.as_ref().and_then(|b| b.search.as_ref()).map(|s| s.generation) else { return };
            self.source_action(serial, next, action, w, cx);
            return;
        }
        let Some(b) = v.project.as_mut().filter(|b| b.owner.is_some() && b.page.is_some() && !b.from_message)
            else { return };
        let Some(s) = b.search.as_mut().filter(|s| s.generation == generation
            && self.selected.as_ref() == Some(&s.owner)) else { return };
        if !s.expanded && !matches!(action, SourceAction::Toggle) { return; }
        if v.snapshot.is_some() != s.preview.is_some() || s.preview.is_some()
            && !matches!(action, SourceAction::Open(_) | SourceAction::Copy(_)) { return; }
        if let SourceAction::Cancel = action {
            if let Some(job) = &s.job {
                job.store(true, Ordering::Release);
                v.notice = "Stopping project search…".into();
                cx.notify();
            }
            return;
        }
        if v.pending || s.job.is_some() { return; }
        if matches!(action, SourceAction::Open(_) | SourceAction::Select(_) | SourceAction::Copy(_) | SourceAction::Navigate(_))
            && s.query.read(cx).value().as_ref() != s.last_query.as_str()
        {
            return;
        }
        match action {
            SourceAction::Toggle => {
                s.expanded = !s.expanded;
                s.generation = s.generation.wrapping_add(1);
                v.notice.clear();
                if s.expanded {
                    s.query.read(cx).focus_handle(cx).focus(w, cx);
                } else {
                    v.focus.focus(w, cx);
                }
            }
            SourceAction::Mode(_) | SourceAction::Case => {
                if let SourceAction::Mode(mode) = action {
                    if s.mode == mode { return; }
                    s.mode = mode;
                    s.link_origin = None;
                    s.position = None;
                    s.operation = None;
                } else {
                    s.case_sensitive = !s.case_sensitive;
                }
                s.clear();
                v.notice.clear();
                s.query.read(cx).focus_handle(cx).focus(w, cx);
            }
            SourceAction::Select(index) => {
                if index >= s.hits().len() { return; }
                s.cursor = index;
                v.notice.clear();
                s.query.read(cx).focus_handle(cx).focus(w, cx);
            }
            SourceAction::Copy(index) => {
                let Some(hit) = s.hits().get(index) else { return };
                if v.snapshot.as_ref().is_some_and(|doc| s.preview != Some(index) || hit.hash != doc.sha) { return; }
                cx.write_to_clipboard(ClipboardItem::new_string(source_location(hit)));
                v.notice = "Copied project-relative path, line and column.".into();
            }
            SourceAction::Run | SourceAction::Open(_) | SourceAction::Navigate(_) => {
                let mut query = s.query.read(cx).value().to_string();
                if let SourceAction::Navigate(operation) = action {
                    if !s.mode.script() || s.mode == ProjectSourceMode::ScriptDiagnostics || super::super::shortcuts::native_composition()
                        || s.query.update(cx, |f,cx| f.marked_text_range(w,cx).is_some())
                        || s.path_filter.update(cx, |f,cx| f.marked_text_range(w,cx).is_some()) { return; }
                    if s.mode != ProjectSourceMode::ScriptLinks {
                        let Some(hit) = s.hits().get(s.cursor).cloned() else { return };
                        if matches!(s.mode, ProjectSourceMode::ScriptOutline | ProjectSourceMode::ScriptSymbols) {
                            let Some((_,name)) = &hit.linked else { return };
                            if !source_identifier(name) || name.encode_utf16().count() > 100 { return; }
                            query = name.clone();
                            s.last_query = name.clone();
                            s.query.update(cx, |input,cx| input.set_value(name.clone(),w,cx));
                        }
                        s.link_origin = Some((hit.path.clone(), hit.hash.clone()));
                        s.position = Some(hit);
                        s.mode = ProjectSourceMode::ScriptLinks;
                    }
                    s.operation = Some(operation);
                }
                let operation = if let SourceAction::Open(index) = action {
                    if v.comments.active || !v.comments.rows.is_empty() || v.comments.writing
                        || v.comments.capturing || v.comments.speech_busy()
                    {
                        v.notice = "Finish or remove file comments before opening another match.".into();
                        cx.notify();
                        return;
                    }
                    let Some(hit) = s.hits().get(index).cloned() else { return };
                    v.notice = "Verifying source file…".into();
                    SourceWork::Open(index, hit)
                } else {
                    if query.trim().is_empty() && s.mode != ProjectSourceMode::ScriptSymbols {
                        v.notice = "Enter text to search for.".into();
                        cx.notify();
                        return;
                    }
                    if !s.mode.document() && query.encode_utf16().count()>100 {
                        v.notice="Search text and names can use up to 100 UTF-16 units.".into();
                        cx.notify();
                        return;
                    }
                    if !s.mode.document() && s.mode != ProjectSourceMode::ScriptSymbols && (s.mode == ProjectSourceMode::Definition || s.mode.script()) && !valid_source_name(s.mode, &query) {
                        v.notice = if s.mode == ProjectSourceMode::ScriptLinks {
                            "Enter a name or a namespace member such as Tools.format."
                        } else {
                            "Enter one identifier beginning with a letter, _ or $."
                        }.into();
                        cx.notify();
                        return;
                    }
                    s.clear();
                    s.last_query = query.clone();
                    v.notice = "Searching project source…".into();
                    if s.mode == ProjectSourceMode::ScriptLinks {
                        let Some((path, hash)) = s.link_origin.clone() else { return };
                        SourceWork::Linked(path, hash, s.position.clone(), s.operation)
                    } else {
                        SourceWork::Search(s.mode, s.case_sensitive, if s.mode.document() { String::new() } else { s.path_filter.read(cx).value().to_string() })
                    }
                };
                // Never treat the current preview's independent owner as the
                // authority for a project-wide operation.
                let original = if s.preview.is_some() { &b.suspended } else { &b.owner };
                let Some(owner) = original.clone() else { return };
                let cancel = Arc::new(AtomicBool::new(false));
                let handoff = s.query.read(cx).focus_handle(cx).is_focused(w)
                    || s.path_filter.read(cx).focus_handle(cx).is_focused(w) || s.run_focus.is_focused(w);
                s.job = Some(cancel.clone());
                v.pending = true;
                if handoff { s.cancel_focus.focus(w, cx); }
                let budget = Deadline::new(v.live.clone()).with_profile(self.saved.profile.clone());
                start_source_work(serial, s.generation, owner, query, operation, cancel, budget, w, cx);
            }
            SourceAction::Cancel | SourceAction::FromSelection(_, _, _) => return,
        }
        cx.notify();
    }
}
