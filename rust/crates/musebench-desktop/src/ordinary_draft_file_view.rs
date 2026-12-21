use super::*;
use crate::ordinary_code_actor::{
    DraftFileAction, DraftFileBinding, DraftFileOutcome, DraftFilePage, DraftFileTicket,
};

#[derive(Default)]
pub(super) struct Picker {
    binding: Option<DraftFileBinding>,
    search: Option<Entity<InputState>>,
    _search_subscription: Option<Subscription>,
    query: String,
    query_edited: bool,
    listing: bool,
    queued_search: Option<String>,
    offset: usize,
    page: Option<DraftFilePage>,
    ticket: Option<DraftFileTicket>,
    message: Option<&'static str>,
}

impl OrdinaryCodeView {
    pub(super) fn draft_files_busy(&self) -> bool {
        self.draft_files.ticket.is_some()
    }

    pub(super) fn draft_file_binding_current(&self, binding: &DraftFileBinding) -> bool {
        self.attachment_shelf()
            .is_some_and(|(owner, selection, shelf)| {
                binding.owner.project_id == owner.project_id
                    && binding.owner.task_id == owner.task_id
                    && binding.selection == *selection
                    && binding.revision == shelf.draft_revision
            })
    }

    fn can_request_draft_files(&self) -> bool {
        !self.closing
            && !self.actor_stopped
            && !self.stale
            && self.pending.is_none()
            && !self.draft_files_busy()
            && self.draft_attachment_removal.is_none()
            && self.retained_draft.is_none()
    }

    fn open_draft_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.can_request_draft_files() {
            return;
        }
        let Some((owner, selection, shelf)) = self.attachment_shelf() else {
            return;
        };
        let binding = DraftFileBinding {
            owner: owner.clone(),
            selection: selection.clone(),
            revision: shelf.draft_revision,
        };
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Filename or path")
                .validate(|text, _| DraftFileAction::valid_query(text))
        });
        let subscription =
            cx.subscribe_in(
                &search,
                window,
                |this, input, event, window, cx| match event {
                    InputEvent::Change
                        if input.read(cx).value().as_ref() != this.draft_files.query.as_str() =>
                    {
                        this.draft_files.query_edited = true;
                        this.draft_files.queued_search = None;
                        this.draft_files.page = None;
                        this.draft_files.message = None;
                        cx.notify();
                    }
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        this.list_draft_files(0, window, cx);
                        cx.notify();
                    }
                    _ => {}
                },
            );
        search.update(cx, |input, cx| input.focus(window, cx));
        self.draft_files = Picker {
            binding: Some(binding),
            search: Some(search),
            _search_subscription: Some(subscription),
            ..Picker::default()
        };
        self.attachment_review = None;
        self.attachment_detail = None;
        self.draft_image = None;
        self.list_draft_files(0, window, cx);
    }

    pub(super) fn focused_draft_file_search(&self, window: &Window, cx: &Context<Self>) -> Option<Entity<InputState>> {
        self.draft_files.search.as_ref()
            .filter(|input| input.read(cx).focus_handle(cx).is_focused(window))
            .cloned()
    }

    fn draft_file_query(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<String> {
        self.draft_files.search.as_ref()?.update(cx, |input, cx| {
            input
                .marked_text_range(window, cx)
                .is_none()
                .then(|| input.value().to_string())
        })
    }

    fn list_draft_files(&mut self, offset: usize, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(query) = self.draft_file_query(window, cx) {
            if offset == 0 && self.draft_files.listing {
                self.draft_files.queued_search = Some(query);
                return;
            }
            self.submit_draft_file_action(DraftFileAction::List { offset, query });
        }
    }

    fn clear_draft_file_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.can_request_draft_files() {
            if let Some(input) = &self.draft_files.search {
                input.update(cx, |input, cx| input.set_value(String::new(), window, cx));
            }
            self.list_draft_files(0, window, cx);
        }
    }

    fn draft_file_review_current(
        &self,
        review_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        !self.draft_files.query_edited
            && self
                .draft_files
                .page
                .as_ref()
                .is_some_and(|page| page.review_id == review_id)
            && self.draft_file_query(window, cx).as_deref() == Some(self.draft_files.query.as_str())
    }

    fn submit_draft_file_action(&mut self, action: DraftFileAction) {
        if !self.can_request_draft_files() {
            return;
        }
        let Some(binding) = self.draft_files.binding.clone() else {
            return;
        };
        if !self.draft_file_binding_current(&binding) {
            return;
        }
        if let DraftFileAction::List { offset, query } = &action {
            self.draft_files.offset = *offset;
            self.draft_files.query.clone_from(query);
            self.draft_files.query_edited = false;
            self.draft_files.page = None;
        }
        let listing = matches!(&action, DraftFileAction::List { .. });
        match self.actor.draft_files(binding, action) {
            Ok(ticket) => {
                self.draft_files.listing = listing;
                self.draft_files.ticket = Some(ticket);
                self.draft_files.message = None;
            }
            Err(_) => {
                self.draft_files.message = Some("Project files are unavailable in this workspace.")
            }
        }
    }

    fn attach_reviewed_draft_file(
        &mut self,
        action: DraftFileAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let DraftFileAction::Attach { review_id, .. } = &action else {
            return;
        };
        if !self.draft_file_review_current(review_id, window, cx) {
            return;
        }
        if self.dirty()
            || self.input.read(cx).value().as_ref() != self.saved.as_str()
            || self.input.update(cx, |input, cx| {
                input.marked_text_range(window, cx).is_some()
            })
        {
            self.draft_files.message =
                Some("Finish and save the current draft text before attaching a file.");
            return;
        }
        self.submit_draft_file_action(action);
    }

    pub(super) fn poll_draft_files(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if let Some(result) = self
            .draft_files
            .ticket
            .as_ref()
            .and_then(DraftFileTicket::poll)
        {
            self.draft_files.ticket = None;
            let was_listing = self.draft_files.listing;
            self.draft_files.listing = false;
            let queued_search = self.draft_files.queued_search.take();
            // An old listing can fail after the user has submitted a newer
            // search. It is read-only, so retry the current queued query even
            // when that earlier listing failed or returned a rejection.
            if was_listing && self.draft_files.binding.as_ref()
                .is_some_and(|binding| self.draft_file_binding_current(binding))
            {
                if let Some(query) = queued_search.as_ref()
                    .filter(|query| self.draft_file_query(window, cx).as_ref() == Some(*query))
                {
                    self.submit_draft_file_action(DraftFileAction::List { offset: 0, query: query.clone() });
                    // Do not display the old page under the new query if the
                    // actor rejected this retry before issuing a ticket.
                    return true;
                }
            }
            match result {
                Ok(DraftFileOutcome::Attached) => {
                    self.draft_files = Picker::default();
                    self.reviewed_shelf = None;
                    self.stale = true;
                    self.status = "Context file attached. Reloading the saved draft…".into();
                }
                Ok(DraftFileOutcome::Listed(page)) => {
                    if self
                        .draft_files
                        .binding
                        .as_ref()
                        .is_some_and(|binding| self.draft_file_binding_current(binding))
                    {
                        if !self.draft_files.query_edited {
                            self.source_file_page_ready(&page);
                            self.draft_files.page = Some(page);
                        }
                    } else {
                        self.draft_files = Picker::default();
                    }
                }
                Ok(DraftFileOutcome::Rejected(message)) => {
                    self.draft_files.page = None;
                    self.draft_files.message = Some(message);
                }
                Err(_) => {
                    self.draft_files.page = None;
                    self.draft_files.message =
                        Some("The context file request was unconfirmed. Review the saved draft.");
                }
            }
            return true;
        }
        if !self.draft_files_busy()
            && self
                .draft_files
                .binding
                .as_ref()
                .is_some_and(|binding| !self.draft_file_binding_current(binding))
        {
            self.draft_files = Picker::default();
            return true;
        }
        false
    }

    pub(super) fn review_source_path(&mut self,path:String,window:&mut Window,cx:&mut Context<Self>){
        if self.draft_files.binding.is_none(){self.open_draft_files(window,cx);}
        if let Some(input)=&self.draft_files.search{input.update(cx,|v,cx|v.set_value(path,window,cx));}
        self.list_draft_files(0,window,cx);
    }
    pub(super) fn close_draft_file_picker(&mut self) {
        if !self.draft_files_busy() {
            self.draft_files = Picker::default();
        }
    }

    pub(super) fn draft_file_picker(&self, busy_elsewhere: bool, cx: &mut Context<Self>) -> Div {
        let busy = busy_elsewhere || self.draft_files_busy();
        let search_blocked = busy_elsewhere || (self.draft_files_busy() && !self.draft_files.listing) || self.actor_stopped || self.stale;
        let opened = self.draft_files.binding.is_some();
        let mut picker = div().flex().flex_col().gap_1().child(
            Button::new("ordinary.draft.context-files")
                .label(if opened {
                    "Close project files"
                } else {
                    "Browse project files"
                })
                .disabled(
                    busy || self.attachment_shelf().is_none() || self.retained_draft.is_some(),
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    if opened {
                        this.close_draft_file_picker();
                    } else {
                        this.open_draft_files(window, cx);
                    }
                    cx.notify();
                })),
        );
        if !opened {
            return picker;
        }
        if let Some(search) = &self.draft_files.search {
            picker = picker.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(search)
                                .aria_label("Search project files by filename or path")
                                .disabled(search_blocked),
                        ),
                    )
                    .child(
                        Button::new("ordinary.draft.context-files.search")
                            .label("Search files")
                            .disabled(search_blocked)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.list_draft_files(0, window, cx);
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("ordinary.draft.context-files.clear-search")
                            .label("Clear search")
                            .disabled(
                                busy || (self.draft_files.query.is_empty()
                                    && !self.draft_files.query_edited),
                            )
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.clear_draft_file_search(window, cx);
                                cx.notify();
                            })),
                    ),
            );
        }
        let mut list = div()
            .id("ordinary.draft.context-files.list")
            .role(Role::Group)
            .aria_label("Eligible project text files")
            .max_h(px(208.))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_1();
        if self.draft_files_busy() {
            list = list.child(
                div()
                    .id("ordinary.draft.context-files.loading")
                    .role(Role::Status)
                    .aria_label("Checking project files")
                    .child("Checking project files…"),
            );
        }
        if let Some(message) = self.draft_files.message {
            list = list.child(
                div()
                    .id("ordinary.draft.context-files.status")
                    .role(Role::Status)
                    .aria_label(message)
                    .child(message),
            );
            list = list.child(
                Button::new("ordinary.draft.context-files.refresh")
                    .label("Review project files again")
                    .disabled(busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.list_draft_files(0, window, cx);
                        cx.notify();
                    })),
            );
        }
        if self.draft_files.query_edited && !self.draft_files_busy() {
            list = list.child("Search to update the file list.");
        }
        list=list.child("Local source navigation: original JS/TS files up to 12,000 bytes and 500 lines. No file is attached or edited by opening it.");
        if let Some(page) = &self.draft_files.page {
            if page.rows.is_empty() {
                list = list.child(if self.draft_files.query.trim().is_empty() {
                    "No eligible text files on this page."
                } else {
                    "No eligible text files match this search."
                });
            }
            for (index, row) in page.rows.iter().enumerate() {
                let summary = format!(
                    "{} ({} bytes, SHA-256 {})",
                    row.path,
                    row.bytes,
                    &row.hash[..12]
                );
                let source_file=row.clone();let source_review=page.review_id.clone();
                let selected = row.clone();
                let review_id = page.review_id.clone();
                list = list.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(summary)
                        .child(Button::new(SharedString::from(format!("ordinary.source.file.{index}")))
                            .label("Open local source").accessibility_label(format!("Open {} for local source navigation",row.path))
                            .disabled(busy||self.dirty()||!super::source_navigation::source_file_eligible(row))
                            .on_click(cx.listener(move|this,_,window,cx|{if this.draft_file_review_current(&source_review,window,cx){this.begin_source_file(source_file.clone(),1,1,false);}cx.notify();})))
                        .child(
                            Button::new(SharedString::from(format!(
                                "ordinary.draft.context-file.{index}"
                            )))
                            .label("Attach")
                            .accessibility_label(format!("Attach {} to this draft", row.path))
                            .disabled(busy || self.dirty())
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.attach_reviewed_draft_file(
                                        DraftFileAction::Attach {
                                            row: selected.clone(),
                                            review_id: review_id.clone(),
                                        },
                                        window,
                                        cx,
                                    );
                                    cx.notify();
                                },
                            )),
                        ),
                );
            }
            let offset = self.draft_files.offset;
            if offset > 0 {
                let review_id = page.review_id.clone();
                picker = picker.child(
                    Button::new("ordinary.draft.context-files.prev")
                        .label("Previous files")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.draft_file_review_current(&review_id, window, cx) {
                                this.list_draft_files(
                                    offset - crate::ordinary_code_actor::DRAFT_FILE_PAGE_SIZE,
                                    window,
                                    cx,
                                );
                            }
                            cx.notify();
                        })),
                );
            }
            if page.has_more {
                let review_id = page.review_id.clone();
                picker = picker.child(
                    Button::new("ordinary.draft.context-files.next")
                        .label("More files")
                        .disabled(busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            if this.draft_file_review_current(&review_id, window, cx) {
                                this.list_draft_files(
                                    offset + crate::ordinary_code_actor::DRAFT_FILE_PAGE_SIZE,
                                    window,
                                    cx,
                                );
                            }
                            cx.notify();
                        })),
                );
            }
        }
        picker.child(list)
    }
}
