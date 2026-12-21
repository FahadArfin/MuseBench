//! Imported messages and attachments are read-only. Only the reviewed
//! removal flow can delete an existing local copy.
use super::*;
use gpui_kit::component::{input::{Input, InputEvent, InputState}};
use musebench_platform::ordinary_profile::{ImportCard, ImportedRemovalReview, SavedImportedChat, SavedImports};

#[path = "ordinary_imports_reader.rs"]
mod reader;
#[path = "ordinary_startup_import_export.rs"]
mod export;

type Query = (Entity<InputState>, Subscription);
pub(super) struct Imports {
    query: Option<Query>,
    from_chat_search: bool,
    searched: bool,
    pending: bool,
    generation: u64,
    catalog: Option<Arc<SavedImports>>,
    reading: Option<reader::Reading>,
    selected: Option<usize>,
    removal: Option<Removal>,
    export: Option<export::State>,
    outcome: Option<String>,
    notice: String,
}

enum Removal { Preparing, Review(Box<ImportedRemovalReview>), Removing }
enum Action { Search, Page(bool), Open(usize) }
enum Loaded { Catalog(SavedImports), Transcript(usize, SavedImportedChat) }

fn query_field(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Query {
    let input = cx.new(|cx|InputState::new(window,cx)
        .placeholder("Search imported titles and messages")
        .validate(|s,_|s.encode_utf16().count() <= 200 && !s.contains('\0')));
    let watch = cx.subscribe_in(&input,window,|view,_,event,window,cx| {
        if view.section != Section::Imports { return; }
        match event {
            InputEvent::PressEnter { secondary:false, shift:false } =>
                view.read_imports(Action::Search,window,cx),
            InputEvent::Change => cx.notify(),
            _ => (),
        }
    });
    (input,watch)
}

impl Imports {
    pub(super) fn new(window:&mut Window,cx:&mut Context<OrdinaryStartupView>) -> Self {
        Self { query:Some(query_field(window,cx)), from_chat_search:false, searched:false, pending:false, generation:0,
            catalog:None, reading:None, selected:None, removal:None, export:None, outcome:None, notice:String::new() }
    }
    pub(super) fn busy(&self) -> bool {
        matches!(self.removal, Some(Removal::Preparing | Removal::Removing))
            || self.export.as_ref().is_some_and(export::State::busy)
    }
    fn selected_card(&self) -> Option<&ImportCard> {
        if self.from_chat_search { return None; }
        self.reading.as_ref()?;
        self.catalog.as_ref()?.items().get(self.selected?)
    }
    pub(super) fn leave(&mut self) {
        if self.busy() { return; }
        self.generation=self.generation.wrapping_add(1);
        self.query=None;
        self.from_chat_search=false;
        self.searched=false;
        self.pending=false;
        self.reading=None;
        self.selected=None;
        self.removal=None;
        self.export=None;
        self.outcome=None;
        self.catalog=None;
        self.notice.clear();
    }
}

pub(super) fn plain(text:&str, max:usize) -> String {
    let mut value=String::new();
    for (i,ch) in text.chars().enumerate() {
        if i>=max { value.push('…'); break; }
        if ch.is_control() || matches!(ch,'\u{061c}'|'\u{200e}'..='\u{200f}'|'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
            value.push(' ');
        } else { value.push(ch); }
    }
    value
}

fn line(id: impl Into<SharedString>, value: String) -> Stateful<Div> {
    let id:SharedString=id.into();
    div().id(id).role(Role::Label).aria_value(value.clone()).child(value)
}

pub(super) fn source(card:&ImportCard) -> String {
    let label=card.source_name.as_deref().map(|s|plain(s,256)).unwrap_or_else(||"Unknown file".into());
    let date=plain(&card.imported_at,80);
    let files = if card.attachment_count > 0 {
        format!(" · {} archived attachments ({} bytes)", card.attachment_count, card.attachment_bytes)
    } else { String::new() };
    let part = card.archive.as_ref().filter(|s| s.parts > 1)
        .map(|s|format!(" · part {} of {}",s.part,s.parts)).unwrap_or_default();
    format!("{} · {}{part} · {} messages{files} · imported {}{}",plain(&card.format,80), label, card.count,
        if date.trim().is_empty() {"date unavailable"}else{&date},if card.simulation {" · simulation"}else{""})
}

pub(super) fn summary(catalog: &SavedImports) -> String {
    let range = catalog.range();
    if catalog.total() == 0 {
        "No saved imports yet.".into()
    } else if catalog.query().is_empty() {
        format!("Showing {}–{} of {} imported chats.", range.start + 1, range.end, catalog.total())
    } else {
        let matches = match catalog.items().len() {
            0 => "No matches".to_owned(),
            1 => "1 match".to_owned(),
            n => format!("{n} matches"),
        };
        let next = if catalog.has_next() { "Continue to search the next group." } else { "End of the library." };
        format!("{matches} in chats {}–{} of {}. {next}", range.start + 1, range.end, catalog.total())
    }
}

impl OrdinaryStartupView {
    pub(super) fn open_import_from_search(
        &mut self, catalog: Arc<SavedImports>, index: usize, w: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.section != Section::Code || self.import_review.open() || self.imports.busy()
            || catalog.items().get(index).is_none()
            || catalog.query() != trim(self.chat_library.query.read(cx).value().as_ref())
        {
            return;
        }
        if !self.navigate_local_section(Section::Imports, w, cx) { return; }
        // Keep the search input, filters and both cursors in the library.
        // Only the original verified page may resolve this row to a transcript.
        self.imports.leave();
        self.imports.from_chat_search = true;
        self.imports.catalog = Some(catalog);
        self.read_imports(Action::Open(index), w, cx);
    }

    fn imports_current(&self,generation:u64) -> bool {
        self.section==Section::Imports && !self.closing && !self.opening
            && self.imports.generation==generation && !self.imports.pending
            && self.imports.removal.is_none() && self.imports.export.is_none()
            && !self.import_review.busy() && !self.import_review.open()
    }

    fn read_imports(&mut self,action:Action,w:&mut Window,cx:&mut Context<Self>) {
        if !self.imports_current(self.imports.generation) { return; }
        let query = if self.imports.from_chat_search {
            if !matches!(action, Action::Open(_)) { return; }
            self.chat_library.query.read(cx).value().to_string()
        } else {
            let Some((search,_))=&self.imports.query else{return;};
            if search.update(cx,|f,cx|f.marked_text_range(w,cx).is_some()) { return; }
            search.read(cx).value().to_string()
        };
        let previous=self.imports.catalog.clone();
        if !matches!(action,Action::Search) && previous.as_ref().is_none_or(|c|c.query()!=trim(&query)) {
            self.imports.notice="Search again to use the new query.".into();
            cx.notify();
            return;
        }
        let first=!self.imports.searched;
        self.imports.searched=true;
        self.imports.pending=true;
        self.imports.reading=None;
        self.imports.selected=None;
        self.imports.outcome=None;
        self.imports.generation=self.imports.generation.wrapping_add(1);
        let generation=self.imports.generation;
        self.imports.notice=match action {
            Action::Open(_)=>"Opening a read-only copy…",
            _=>"Reading imported chats…",
        }.into();
        let owner=self.saved.profile.clone();
        let profile=owner.clone();
        let read=cx.background_executor().spawn(async move {
            let deadline=Instant::now()+Duration::from_secs(7);
            match action {
                Action::Search=>SavedImports::search(profile,&query,deadline).ok().map(Loaded::Catalog),
                Action::Page(forward)=>previous?.page(forward,deadline).ok().map(Loaded::Catalog),
                Action::Open(index)=>previous?.open(index,deadline).ok().map(|chat|Loaded::Transcript(index,chat)),
            }
        });
        cx.spawn_in(w,async move |this,cx| {
            let result=read.await;
            let _=this.update_in(cx,|view,w,cx| {
                if view.imports.generation!=generation { return; }
                view.imports.pending=false;
                if view.section!=Section::Imports || view.closing { return; }
                if !Arc::ptr_eq(&view.saved.profile, &owner) {
                    view.imports.leave();
                    cx.notify();
                    return;
                }
                match result {
                    Some(Loaded::Catalog(catalog)) => {
                        view.imports.notice=summary(&catalog);
                        view.imports.catalog=Some(Arc::new(catalog));
                    }
                    Some(Loaded::Transcript(index,chat)) => {
                        let mut reading=reader::Reading::new(index,chat);
                        reading.load(w,cx);
                        view.imports.reading=Some(reading);
                        view.imports.selected=(!view.imports.from_chat_search).then_some(index);
                        view.imports.notice.clear();
                    }
                    None => {
                        view.imports.catalog=None;
                        view.imports.notice=if view.imports.from_chat_search {
                            view.chat_library.invalidate_imports();
                            "Could not verify the imported copy. Return to search results and search again."
                        } else {
                            "The saved library changed or could not be read. Refresh to load a new copy."
                        }.into();
                    }
                }
                cx.notify();
            });
        }).detach();
        if !first { cx.notify(); }
    }

    fn review_import_removal(&mut self, generation:u64, w:&mut Window, cx:&mut Context<Self>) {
        if !self.imports_current(generation) || self.busy()
            || !self.imports.selected_card().is_some_and(|card|card.complete_metadata) {
            return;
        }
        let (Some(catalog),Some(index))=(self.imports.catalog.clone(),self.imports.selected) else{return;};
        self.imports.generation=self.imports.generation.wrapping_add(1);
        let serial=self.imports.generation;
        self.imports.notice.clear();
        self.imports.removal=Some(Removal::Preparing);
        let task=cx.background_executor().spawn(async move {
            catalog.review_removal(index,Instant::now()+Duration::from_secs(10))
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=task.await;
            let _=this.update(cx,|view,cx|{
                let state=&mut view.imports;
                if state.generation!=serial || !matches!(state.removal,Some(Removal::Preparing)) { return; }
                state.removal=None;
                if view.section!=Section::Imports || view.closing || view.import_review.open()
                    || state.selected!=Some(index) || state.selected_card().is_none() {
                    state.leave();
                } else {
                    match result {
                        Ok(review)=>state.removal=Some(Removal::Review(Box::new(review))),
                        Err(reason)=>{
                            state.reading=None;
                            state.selected=None;
                            state.catalog=None;
                            state.notice=format!("Could not prepare removal. {} Refresh the library before retrying.",plain(&reason,400));
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn confirm_import_removal(&mut self, generation:u64, w:&mut Window, cx:&mut Context<Self>) {
        if self.section!=Section::Imports || self.closing || self.opening || self.busy()
            || self.import_review.open() || self.imports.pending || self.imports.generation!=generation
            || self.imports.selected_card().is_none() || !matches!(self.imports.removal,Some(Removal::Review(_))) {
            return;
        }
        // Consume the exact reviewed grant before starting a single write.
        let Some(Removal::Review(review))=self.imports.removal.take() else{return;};
        self.imports.removal=Some(Removal::Removing);
        self.imports.generation=self.imports.generation.wrapping_add(1);
        let serial=self.imports.generation;
        let task=cx.background_executor().spawn(async move {
            review.confirm(Instant::now()+Duration::from_secs(15))
        });
        cx.spawn_in(w,async move|this,cx|{
            let result=task.await;
            let _=this.update_in(cx,|view,w,cx|{
                if view.imports.generation!=serial || !matches!(view.imports.removal,Some(Removal::Removing)) { return; }
                view.imports.removal=None;
                view.chat_library.invalidate_imports();
                view.imports.reading=None;
                view.imports.selected=None;
                view.imports.catalog=None;
                if view.section!=Section::Imports || view.closing || view.import_review.open() {
                    view.imports.leave();
                    return;
                }
                match result {
                    Ok(())=>{
                        view.read_imports(Action::Search,w,cx);
                        view.imports.outcome=Some("Local imported copy removed. The original file and project chats are unchanged.".into());
                    }
                    Err(reason)=>{
                        view.imports.notice=format!("Removal could not be confirmed. {} Refresh the library to see the saved state.",plain(&reason,400));
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn import_removal_panel(&self, mut panel:Stateful<Div>, cx:&mut Context<Self>) -> Stateful<Div> {
        let state=&self.imports;
        let generation=state.generation;
        let Some(card)=state.selected_card() else {return panel;};
        let title=plain(&card.title,4096);
        panel=panel.child(div().id("ordinary.imports.remove.heading").role(Role::Heading)
            .aria_label("Remove this imported copy?").child("Remove this imported copy?"))
            .child(line("ordinary.imports.remove.title",if title.trim().is_empty(){"Untitled conversation".into()}else{title}))
            .child(line("ordinary.imports.remove.origin",source(card)));
        if let Some(hash)=&card.source_digest {
            panel=panel.child(line("ordinary.imports.remove.digest",format!("Original file SHA-256 · {hash}")));
        }
        if state.busy() {
            let status=if matches!(state.removal,Some(Removal::Preparing)) {
                "Checking the saved conversation…"
            } else { "Removing the reviewed local copy…" };
            return panel.child(div().id("ordinary.imports.remove.status").role(Role::Status)
                .aria_label(status).child(status));
        }
        panel.child(line("ordinary.imports.remove.warning",
            format!("This permanently removes all {} messages and their archived attachments in this local copy. You cannot undo this here. The original export file, other imports and project chats will stay unchanged.",card.count)))
            .child(Button::new("ordinary.imports.remove.cancel").label("Keep imported copy")
                .on_activate(false,cx.listener(move |this,_,_,cx|{
                    if this.section==Section::Imports && this.imports.generation==generation
                        && matches!(this.imports.removal,Some(Removal::Review(_))) {
                        this.imports.removal=None;
                        this.imports.generation=this.imports.generation.wrapping_add(1);
                        cx.notify();
                    }
                })))
            .child(Button::new("ordinary.imports.remove.confirm").label("Permanently remove this local copy")
                .on_activate(self.busy(),cx.listener(move |this,_,w,cx|this.confirm_import_removal(generation,w,cx))))
    }

    pub(super) fn render_imports(&mut self, window:&mut Window,cx:&mut Context<Self>) -> impl IntoElement {
        if !self.imports.from_chat_search {
            if self.imports.query.is_none() { self.imports.query=Some(query_field(window,cx)); }
            if !self.imports.searched { self.read_imports(Action::Search,window,cx); }
        }
        let state=&self.imports;
        let generation=state.generation;
        let busy=!self.imports_current(generation);
        let mut panel=div().id("ordinary.imports.panel").flex_1().min_h_0().flex().flex_col().gap_2().overflow_y_scroll()
            .child(div().id("ordinary.imports.heading").role(Role::Heading)
                .aria_label("Imported chats").child("Imported chats"))
            .child(line("ordinary.imports.info","Read-only local copies. Your active chat and draft stay in place.".into()));
        if state.export.is_some() {
            return self.import_export_panel(panel, cx);
        }
        if state.from_chat_search {
            panel = panel.child(Button::new("ordinary.imports.search-back").label("Back to search results")
                .on_activate(self.busy(), cx.listener(move |view, _, w, cx| {
                    if view.section == Section::Imports && view.imports.from_chat_search
                        && view.imports.generation == generation && view.navigate_local_section(Section::Code, w, cx)
                    {
                        view.imports.leave();
                        if view.chat_library.is_open() { view.chat_library.focus_search(w, cx); }
                    }
                })));
            if !state.notice.is_empty() {
                panel = panel.child(div().id("ordinary.imports.search-status").role(Role::Status)
                    .aria_label(state.notice.clone()).child(state.notice.clone()));
            }
            return match &state.reading {
                Some(reading) => self.import_export_button(reading.panel(self, panel, cx), cx),
                None => panel,
            };
        }
        if state.removal.is_some() { return self.import_removal_panel(panel,cx); }
        if let Some(outcome)=&state.outcome {
            panel=panel.child(div().id("ordinary.imports.outcome").role(Role::Status)
                .aria_label(outcome.clone()).child(outcome.clone()));
        }
        panel=panel.child(Button::new("ordinary.imports.open").label("Import conversation file…")
                .on_activate(busy||self.busy(),cx.listener(move |this,_,w,cx| {
                    if this.imports_current(generation) && !this.busy() { this.open_conversation_import(w,cx); }
                })));
        if state.reading.is_none() {
            panel=panel.child("Choose ChatGPT, Claude or MuseBench JSON or ZIP, Markdown or plain text. Review up to 128 MiB of source and 32 MiB of decoded conversation data. ZIPs can include local attachments.");
        }
        if !state.notice.is_empty() {
            panel=panel.child(div().id("ordinary.imports.notice").role(Role::Status)
                .aria_label(state.notice.clone()).child(state.notice.clone()));
        }
        if let Some(reading)=&state.reading {
            if state.selected_card().is_some_and(|card| !card.complete_metadata) {
                return self.import_export_button(reading.panel(self,panel,cx),cx)
                    .child("The saved format or message count is missing. You can read this local copy, but removal is unavailable.");
            }
            return self.import_export_button(reading.panel(self,panel,cx),cx)
                .child(Button::new("ordinary.imports.remove").label("Remove this imported copy…")
                    .on_activate(busy || self.busy() || state.selected_card().is_none(),
                        cx.listener(move|this,_,w,cx|this.review_import_removal(generation,w,cx))));
        }
        let Some((field,_))=&state.query else{return panel;};
        let query=field.read(cx).value().to_string();
        panel=panel.child(Input::new(field).aria_label("Search imported chats").disabled(busy))
            .child(div().flex().flex_wrap().gap_2()
                .child(Button::new("ordinary.imports.search").label("Search imports")
                    .on_activate(busy,cx.listener(move |this,_,w,cx| {
                        if this.imports_current(generation) { this.read_imports(Action::Search,w,cx); }
                    })))
                .child(Button::new("ordinary.imports.reset")
                    .label(if query.is_empty() {"Refresh imports"}else{"Show all imports"})
                    .on_activate(busy,cx.listener(move |this,_,w,cx| {
                        if !this.imports_current(generation) { return; }
                        if let Some((input,_))=&this.imports.query {
                            if input.update(cx,|f,cx|f.marked_text_range(w,cx).is_some()) { return; }
                            input.update(cx,|f,cx|f.set_value("",w,cx));
                        }
                        this.read_imports(Action::Search,w,cx);
                    }))));
        let Some(catalog)=&state.catalog else{return panel;};
        if trim(&query)!=catalog.query() {
            return panel.child("Press Enter to search the library.");
        }
        let mut pages=div().flex().flex_wrap().gap_2();
        for (id,label,forward,available) in [
            ("ordinary.imports.previous","Previous imports",false,catalog.has_previous()),
            ("ordinary.imports.next",if catalog.query().is_empty(){"More imports"}else{"Continue search"},true,catalog.has_next())
        ] {
            pages=pages.child(Button::new(id).label(label).on_activate(busy||!available,
                cx.listener(move |this,_,w,cx| {
                    if this.imports_current(generation) { this.read_imports(Action::Page(forward),w,cx); }
                })));
        }
        panel=panel.child(pages);
        for (index,card) in catalog.items().iter().enumerate() {
            let title=plain(&card.title,240);
            let mut row=div().flex().flex_col().gap_1().p_2()
                .child(Button::new(SharedString::from(format!("ordinary.imports.chat.{index}")))
                    .label(if title.trim().is_empty() {"Untitled conversation".into()}else{title})
                    .on_activate(busy,cx.listener(move |this,_,w,cx|{
                        if this.imports_current(generation){this.read_imports(Action::Open(index),w,cx);}
                    })))
                .child(line(format!("ordinary.imports.source.{index}"),source(card)));
            if let Some(snippet)=&card.snippet {
                row=row.child(line(format!("ordinary.imports.snippet.{index}"),plain(snippet,266)));
            }
            panel=panel.child(row);
        }
        panel
    }
}

pub(super) fn trim(query:&str) -> &str {
    query.trim_matches(|c:char| c=='\u{feff}' || c!='\u{85}' && c.is_whitespace())
}

#[cfg(test)]
mod imported_plain_tests {
    use super::plain;

    #[::core::prelude::v1::test]
    fn imported_labels_neutralize_arabic_direction_mark() {
        assert_eq!(plain("first\u{061c}second", 100), "first second");
        assert_eq!(plain("مرحبا بالعالم", 100), "مرحبا بالعالم");
    }
}
