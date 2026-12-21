use super::*;
use gpui_kit::component::input::{Input, InputState};
use musebench_platform::ordinary_profile::{DraftFilePage, DraftFileRow};
#[path = "ordinary_composer_paste.rs"]
mod paste;

pub(super) struct Files {
    request: std::rc::Rc<()>,
    paste: Option<paste::Review>,
    undo: Option<DraftFileRow>,
    query: Entity<InputState>,
    current: Option<DraftFilePage>,
    attached: Option<Vec<DraftFileRow>>,
    removing: Option<(usize, DraftFileRow)>,
    expanded: bool,
    _edit: Subscription,
}

impl Files {
    pub(super) fn reviewing_paste(&self) -> bool { self.paste.is_some() }
    pub(super) fn show_search(&mut self, query: &str, w: &mut Window, cx: &mut App) {
        self.expanded = true;
        self.removing = None;
        self.current = None;
        self.query.update(cx, |field, cx| {
            field.set_value(query.to_owned(), w, cx);
            field.focus(w, cx);
        });
    }
    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let query = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search project files")
                .validate(|v, _| {
                    v.encode_utf16().count() <= 200 && !v.chars().any(char::is_control)
                })
        });
        let edit = cx.subscribe_in(&query, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.composer.files.current = None;
                cx.notify();
            }
        });
        Self {
            request: std::rc::Rc::new(()),
            paste: None,
            undo: None,
            query,
            current: None,
            attached: Some(Vec::new()),
            removing: None,
            expanded: false,
            _edit: edit,
        }
    }
    pub(super) fn accept(&mut self, owner: &OrdinarySavedComposer) {
        self.request = std::rc::Rc::new(());
        self.attached = owner.saved_file_rows().ok();
        self.current = None;
        self.removing = None;
    }
}

fn current_file_request(current: &std::rc::Rc<()>, expected: &std::rc::Rc<()>) -> bool {
    std::rc::Rc::ptr_eq(current, expected)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn draft_file_request_rejects_replaced_owner() {
    let first = std::rc::Rc::new(());
    let next = std::rc::Rc::new(());
    assert!(current_file_request(&first, &first.clone()));
    assert!(!current_file_request(&next, &first));
}

enum Operation {
    Paste(u128, String),
    Browse(usize),
    Attach(DraftFilePage, usize),
    Remove(usize, DraftFileRow),
}

impl OrdinaryStartupView {
    pub(super) fn draft_file_trigger(&self, disabled: bool, cx: &mut Context<Self>) -> Button {
        let state = &self.composer.files;
        let owner = self.selected.clone();
        let label = if state.expanded { "Close project files" } else { "Add project files" };
        Button::new("ordinary.draft.files.toggle").ghost().icon(ShellIcon::FolderOpen)
            .selected(state.expanded).tooltip(label).accessibility_label(label)
            .on_activate(disabled || self.composer.busy() || !self.composer_available() || self.composer_review_open()
                || self.composer.files.reviewing_paste(), cx.listener(move |this, _, w, cx| {
                if this.selected != owner || !this.composer_available() || this.composer.busy()
                    || this.composer_review_open() || this.composer.files.reviewing_paste() || this.composer.composing(w, cx) { return; }
                let f = &mut this.composer.files;
                f.expanded = !f.expanded;
                f.removing = None;
                f.current = None;
                cx.notify();
            }))
    }

    pub(super) fn draft_file_controls(
        &self,
        mut panel: Div,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let state = &self.composer.files;
        if state.expanded || state.reviewing_paste() || state.undo.is_some() {
            panel = self.paste_controls(panel, disabled, cx);
        }
        if !state.expanded || state.reviewing_paste() {
            return panel;
        }
        panel = panel.child("Project files");
        let Some(attached)=state.attached.as_ref() else { return panel.child("These saved file references could not be read."); };
        for (index, file) in attached.iter().enumerate() {
            let row = file.clone();
            let confirm = state
                .removing
                .as_ref()
                .is_some_and(|(n, f)| *n == index && f == file);
            panel = panel.child(
                Button::new(("ordinary.draft.files.remove", index))
                    .label(format!(
                        "{} {}",
                        if confirm {
                            "Confirm removal of"
                        } else {
                            "Remove"
                        },
                        file.path
                    ))
                    .on_activate(
                        disabled,
                        cx.listener(move |this, _, window, cx| {
                            if confirm {
                                this.update_draft_files(
                                    Operation::Remove(index, row.clone()),
                                    window,
                                    cx,
                                );
                            } else {
                                this.composer.files.removing = Some((index, row.clone()));
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        if state.removing.is_some() {
            panel = panel.child(
                Button::new("ordinary.draft.files.keep")
                    .label("Keep attached file")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, _, cx| {
                            this.composer.files.removing = None;
                            cx.notify();
                        }),
                    ),
            );
        }
        if attached.len() >= 8 {
            return panel.child("Eight project files are attached.");
        }
        panel = panel
            .child(
                Input::new(&state.query)
                    .aria_label("Search project files")
                    .disabled(disabled),
            )
            .child(
                Button::new("ordinary.draft.files.search")
                    .label("Find project files")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, window, cx| {
                            this.update_draft_files(Operation::Browse(0), window, cx)
                        }),
                    ),
            );
        if let Some(page) = &state.current {
            if page.rows().is_empty() {
                panel = panel.child("No matching project files.");
            }
            for (index, row) in page.rows().iter().enumerate() {
                let expected=row.clone();
                panel = panel.child(
                    Button::new(("ordinary.draft.files.attach", index))
                        .label(format!("Attach {}", row.path))
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, window, cx| {
                                if this.composer.files.current.as_ref().and_then(|p|p.rows().get(index))!=Some(&expected) { return; }
                                if let Some(page) = this.composer.files.current.take() {
                                    this.update_draft_files(
                                        Operation::Attach(page, index),
                                        window,
                                        cx,
                                    );
                                }
                            }),
                        ),
                );
            }
            for (id, label, offset) in [
                (
                    "ordinary.draft.files.previous",
                    "Previous files",
                    page.offset.checked_sub(16),
                ),
                (
                    "ordinary.draft.files.next",
                    "Next files",
                    page.has_more.then_some(page.offset + 16),
                ),
            ] {
                if let Some(next) = offset {
                    panel = panel.child(Button::new(id).label(label).on_activate(
                        disabled,
                        cx.listener(move |this, _, window, cx| {
                            this.update_draft_files(Operation::Browse(next), window, cx)
                        }),
                    ));
                }
            }
        }
        panel
    }

    fn update_draft_files(&mut self, op: Operation, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.composer.state != State::Ready
            || self.composer.bound != self.selected
            || self.composer.needs_review(window, cx)
            || self.composer.close_review
            || self
                .composer
                .files
                .query
                .update(cx, |v, cx| v.marked_text_range(window, cx).is_some())
        {
            return;
        }
        let Some(mut owner) = self.composer.owner.take() else {
            return;
        };
        let query = self.composer.files.query.read(cx).value().to_string();
        let target = self.selected.clone();
        let browsing = matches!(op, Operation::Browse(_));
        let paste = match &op {
            Operation::Paste(stamp, _) => Some((*stamp,format!("pasted-text-{stamp}.txt"))),
            _ => None,
        };
        self.composer.state = if browsing {
            State::ReadingFiles
        } else {
            State::Saving
        };
        self.composer.files.request = std::rc::Rc::new(());
        let request = self.composer.files.request.clone();
        self.composer.files.current = None;
        self.composer.files.removing = None;
        let work = cx.background_executor().spawn(async move {
            let until = Instant::now() + Duration::from_secs(12);
            let result = match op {
                Operation::Paste(stamp, text) => owner.attach_paste(stamp, &text, until).map(|_| None),
                Operation::Browse(offset) => owner.file_page(&query, offset, until).map(Some),
                Operation::Attach(page, index) => owner
                    .attach_reviewed_file(&page, index, until)
                    .map(|_| None),
                Operation::Remove(index, file) => {
                    owner.remove_saved_file(index, &file, until).map(|_| None)
                }
            };
            (owner, query, result)
        });
        cx.spawn_in(window,async move|this,cx|{
            let (owner,query,result)=work.await;
            let _=this.update_in(cx,|this,window,cx|{
                if !current_file_request(&this.composer.files.request, &request)
                    || this.composer.state != if browsing { State::ReadingFiles } else { State::Saving } {
                    return;
                }
                // The worker owns the old composer. Never detach a replacement
                // owner that appeared while the operation was in flight.
                if this.composer.owner.is_some() { return; }
                if this.selected!=target || this.composer.bound!=target {
                    this.composer.state=State::Empty;
                    this.composer.detach();
                    this.ensure_composer(window,cx);
                } else {
                    this.composer.state=State::Ready;
                    let failed = result.is_err();
                    match result {
                        Ok(page)=>{
                            this.composer.files.accept(&owner);
                            if this.composer.files.query.read(cx).value().as_ref()==query.as_str() {this.composer.files.current=page;}
                            this.composer.status=if browsing { String::new() }else{"Draft files updated.".into()};
                        }
                        Err(ColdComposerError::Unsupported)=>this.composer.status="These files are unavailable for this draft. Select up to eight text files totaling 24,000 characters.".into(),
                        Err(ColdComposerError::Stale)=>{this.composer.state=State::Stale;this.composer.status="The draft or its project files changed. Reload before editing.".into();}
                        Err(ColdComposerError::Unknown)=>{this.composer.state=State::Unknown;this.composer.status="The file change could not be confirmed. Reopen to review the saved draft.".into();}
                    }
                    if let Some((stamp,path)) = paste {
                        if failed {
                            this.composer.files.mark_paste_failed(stamp);
                            this.composer.status = format!("Attachment not confirmed. Check the project for {path} before retrying. {}", this.composer.status);
                        } else {
                            this.composer.files.paste = None;
                            this.composer.files.undo = owner.saved_file_rows().ok()
                                .and_then(|rows| rows.into_iter().find(|r| r.path == path));
                            this.composer.status = format!("Created and attached {path}. Nothing sent.");
                        }
                    }
                    this.composer.owner=Some(owner);
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
