use super::*;
use gpui_kit::component::{
    input::{Input, InputEvent, InputState, Textarea, TextareaState},
};
use musebench_platform::ordinary_profile::{
    ColdComposerError, DraftFileRow, OrdinarySavedShelf, ParkedDraft, ShelfChange,
};

include!("ordinary_startup_prompt_shelf_files.rs");
include!("ordinary_startup_prompt_shelf_annotations.rs");
mod project_images {
    use super::*;
    include!("ordinary_startup_prompt_shelf_images.rs");
}

mod arguments {
    include!("ordinary_startup_prompt_arguments.rs");
}

fn shelf_page(count: usize, requested: usize) -> (usize, usize) {
    let pages = count.saturating_add(19) / 20;
    (requested.min(pages.saturating_sub(1)), pages)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn shelf_pages_cover_bounded_results_and_clamp_after_filtering() {
    assert_eq!(shelf_page(0, 5), (0, 0));
    assert_eq!(shelf_page(20, 1), (0, 1));
    assert_eq!(shelf_page(21, 1), (1, 2));
    assert_eq!(shelf_page(200, 50), (9, 10));
}

struct ArgumentReview {
    slot: String,
    input: Entity<InputState>,
    copied: bool,
    _change: Subscription,
}

struct ShelfEdit {
    annotation: Option<AnnotationEdit>,
    slot: Option<String>,
    original: String,
    mode: String,
    attachments: bool,
}

pub(super) struct ShelfPane {
    current: Option<OrdinarySavedShelf>,
    selected: Option<Selection>,
    new_owner: bool,
    pub writing: bool,
    unknown: bool,
    status: String,
    input: Entity<TextareaState>,
    _change: Subscription,
    search: Entity<InputState>,
    prompt_page: usize,
    _search_change: Subscription,
    file_search: Entity<InputState>,
    _file_search_change: Subscription,
    file_picker: bool,
    file_page: bool,
    file_remove: Option<(usize, DraftFileRow)>,
    image_remove: Option<(usize, String, bool)>,
    saved_preview: Option<(String, usize, bool, bool, std::sync::Arc<RenderImage>)>,
    image_preview: Option<(usize, String, bool, std::sync::Arc<RenderImage>)>,
    review: Option<ArgumentReview>,
    edit: Option<ShelfEdit>,
    mode: String,
    remove: Option<String>,
    move_review: Option<String>,
}
impl ShelfPane {
    pub(super) fn private_review_visible(&self) -> bool {
        self.edit.as_ref().is_some_and(|e| e.annotation.is_some())
            || self.review.is_some() || self.file_picker || self.file_remove.is_some() || self.image_remove.is_some()
            || self.image_preview.is_some() || self.saved_preview.is_some()
    }

    pub(super) fn new(window: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 10)
                .placeholder("Write a prompt")
        });
        let search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search text, mode or attachments")
                .validate(|s, _| s.encode_utf16().count() <= 256)
        });
        let search_change = cx.subscribe_in(&search, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.shelf.remove = None;
                this.shelf.prompt_page = 0;
                cx.notify();
            }
        });
        let file_search = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Search project files")
                .validate(|s, _| s.encode_utf16().count() <= 200 && !s.chars().any(char::is_control))
        });
        let file_search_change = cx.subscribe_in(&file_search, window, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.shelf.file_page = false;
                this.shelf.file_remove = None;
                cx.notify();
            }
        });
        let sub = cx.subscribe_in(&input, window, |_, _, e, _, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            current: None,
            selected: None,
            new_owner: false,
            writing: false,
            unknown: false,
            status: String::new(),
            input,
            _change: sub,
            search,
            prompt_page: 0,
            _search_change: search_change,
            file_search,
            _file_search_change: file_search_change,
            file_picker: false,
            file_page: false,
            file_remove: None,
            image_remove: None,
            saved_preview: None,
            image_preview: None,
            review: None,
            edit: None,
            mode: "chat".into(),
            remove: None,
            move_review: None,
        }
    }
    pub(super) fn dirty(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.review.is_some() || self.edit.as_ref().is_some_and(|e| {
            self.mode != e.mode
                || self.input.read(cx).value().as_ref() != e.original.as_str()
                || self
                    .input
                    .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
        })
    }
}
fn describe(d: &ParkedDraft) -> Div {
    let mut b = div().flex().flex_col().child(if d.text.is_empty() {
        "Attachment prompt".to_owned()
    } else {
        d.text.clone()
    });
    if !d.files.is_empty() {
        b = b.child(format!("Files · {}", d.files.join(", ")));
    }
    if !d.images.is_empty() {
        b = b.child(format!("Images · {}", d.images.join(", ")));
    }
    if d.annotations > 0 {
        b = b.child(format!("Browser annotations · {}", d.annotations));
    }
    b
}
impl OrdinaryStartupView {
    fn available_saved_text(&self, slot: &str) -> Option<&str> {
        let view = self.shelf.current.as_ref()?;
        if self.busy()
            || self.closing
            || self.section != Section::PromptShelf
            || self.shelf.unknown
            || view.staged
            || self.selected.is_none()
            || self.shelf.selected != self.selected
            || self.selected != self.saved.sidebar.active
            || self.shelf.edit.is_some()
            || self.shelf.remove.is_some()
            || self.shelf.move_review.is_some()
            || self.shelf.file_picker
            || self.shelf.saved_preview.is_some()
            || self.shelf.image_preview.is_some()
            || self.shelf.image_remove.is_some()
            || self.shelf.file_remove.is_some()
        {
            return None;
        }
        view.entries
            .iter()
            .find(|e| e.id == slot)
            .map(|e| e.draft.text.as_str())
    }

    fn start_argument_review(&mut self, slot: String, w: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Arguments")
                .validate(|value, _| arguments::valid_arguments(value))
        });
        let change = cx.subscribe_in(&input, w, |this, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                if let Some(review) = &mut this.shelf.review {
                    review.copied = false;
                }
                cx.notify();
            }
        });
        input.update(cx, |i, cx| i.focus(w, cx));
        self.shelf.review = Some(ArgumentReview {
            slot,
            input,
            copied: false,
            _change: change,
        });
        cx.notify();
    }

    fn render_argument_review(&self, review: &ArgumentReview, cx: &mut Context<Self>) -> Div {
        let mut pane = div()
            .flex()
            .flex_col()
            .gap_2()
            .child("Fill arguments · Text only")
            .child(
                Button::new("ordinary.saved.arguments-discard")
                    .label("Discard arguments and return")
                    .on_activate(
                        false,
                        cx.listener(|this, _, _, cx| {
                            this.shelf.review = None;
                            cx.notify();
                        }),
                    ),
            );
        let Some(template) = self.available_saved_text(&review.slot) else {
            return pane.child("Prompt unavailable. Return and refresh saved prompts.");
        };
        let raw = review.input.read(cx).value().to_string();
        pane = pane.child(template.to_owned())
            .child("Use double quotes to group words for $1 through $99. $ARGUMENTS keeps the whole line, including quotes.")
            .child("Up to 4,096 bytes. Copy excludes attachments. Saved prompts and drafts stay unchanged.")
            .child(Input::new(&review.input).aria_label("Saved prompt arguments"));
        let preview = match arguments::expand(template, &raw) {
            Ok(text) => text,
            Err(error) => return pane.child(error),
        };
        let input_id = review.input.entity_id();
        pane = pane.child("Preview").child(preview.clone()).child(
            Button::new("ordinary.saved.arguments-copy")
                .label("Copy expanded text")
                .on_activate(
                    false,
                    cx.listener(move |this, _, w, cx| {
                        let Some(active) = &this.shelf.review else {
                            return;
                        };
                        if active.input.entity_id() != input_id
                            || active
                                .input
                                .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
                            || active.input.read(cx).value().as_ref() != raw.as_str()
                            || this
                                .available_saved_text(&active.slot)
                                .and_then(|text| arguments::expand(text, &raw).ok())
                                .as_ref()
                                != Some(&preview)
                        {
                            return;
                        }
                        cx.write_to_clipboard(ClipboardItem::new_string(preview.clone()));
                        if let Some(active) = &mut this.shelf.review {
                            active.copied = true;
                        }
                        cx.notify();
                    }),
                ),
        );
        if review.copied {
            pane = pane.child("Expanded text copied.");
        }
        pane
    }

    fn edit_shelf_prompt(&mut self, slot: Option<String>, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy()
            || self.shelf.unknown
            || self.shelf.review.is_some()
            || self.shelf.edit.is_some()
            || self.shelf.selected != self.selected
            || self.selected != self.saved.sidebar.active
        {
            return;
        }
        let Some(view) = &self.shelf.current else {
            return;
        };
        if view.staged {
            return;
        }
        let draft = match &slot {
            None if self.shelf.new_owner => view.draft.as_ref(),
            Some(id) => {
                let Some(entry) = view.entries.iter().find(|entry| &entry.id == id) else {
                    return;
                };
                Some(&entry.draft)
            }
            None => return,
        };
        let original = draft.map(|d| d.text.clone()).unwrap_or_default();
        let mode = draft
            .map(|d| d.mode.clone())
            .unwrap_or_else(|| "chat".into());
        let attachments =
            draft.is_some_and(|d| !d.files.is_empty() || !d.images.is_empty() || d.annotations > 0);
        self.shelf
            .input
            .update(cx, |i, cx| i.set_value(original.clone(), w, cx));
        self.shelf.mode = mode.clone();
        self.shelf.remove = None;
        self.shelf.move_review = None;
        self.shelf.edit = Some(ShelfEdit {
            annotation: None,
            slot,
            original,
            mode,
            attachments,
        });
        cx.notify();
    }

    pub(super) fn open_saved_shelf(
        &mut self,
        new_owner: bool,
        action: Option<ShelfChange>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.busy() || self.shelf.review.is_some() || self.shelf.unknown && action.is_some() {
            return;
        }
        let editing = matches!(
            action,
            Some(ShelfChange::SaveProjectDraft(..) | ShelfChange::EditSaved { .. }
                | ShelfChange::ChangeProjectAnnotation { .. })
        );
        if !editing && !self.allow_native_navigation(w, cx) {
            return;
        }
        if editing
            && self
                .shelf
                .input
                .update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
        {
            return;
        }
        let Some(selected) = self
            .saved
            .sidebar
            .active
            .clone()
            .filter(|s| self.selected.as_ref() == Some(s))
        else {
            self.status = "Open a saved project first.".into();
            cx.notify();
            return;
        };
        let new_owner = new_owner || selected.task_id.is_none();
        if action.is_some()
            && (self.shelf.selected.as_ref() != Some(&selected)
                || self.shelf.new_owner != new_owner
                || self.shelf.current.is_none())
        {
            self.shelf.status = "The selection changed. Refresh saved prompts.".into();
            cx.notify();
            return;
        }
        if let Some(ShelfChange::AttachProjectFile { index, expected }) = &action {
            if !new_owner || !self.shelf.file_picker || !self.shelf.file_page
                || self.shelf.edit.is_some() || self.shelf.file_remove.is_some()
                || self.shelf.file_search.update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
                || self.shelf.current.as_ref().and_then(|view| view.reviewed_project_files())
                    .and_then(|(rows, _, _)| rows.get(*index)) != Some(expected)
            {
                return;
            }
        }
        if let Some(ShelfChange::RemoveProjectFile { index, expected }) = &action {
            if !new_owner || !self.shelf.file_picker || self.shelf.edit.is_some()
                || !self.shelf.file_remove.as_ref().is_some_and(|(n, row)| n == index && row == expected)
            {
                return;
            }
        }
        if let Some(ShelfChange::RemoveProjectImage { index, id }) = &action {
            if !new_owner || self.shelf.edit.is_some() || self.shelf.file_picker
                || !self.shelf.image_remove.as_ref().is_some_and(|(n, image, _)| n == index && image == id)
            {
                return;
            }
        }
        if let Some(ShelfChange::Remove(id)) = &action {
            if self.shelf.remove.as_ref() != Some(id) {
                return;
            }
        }
        if let Some(ShelfChange::ChangeProjectAnnotation { index, id, note }) = &action {
            let Some(edit) = &self.shelf.edit else { return };
            let Some(annotation) = &edit.annotation else { return };
            let input = self.shelf.input.read(cx).value();
            if !new_owner || self.section != Section::PromptShelf || self.closing
                || annotation.index != *index || &annotation.id != id
                || annotation.removing != note.is_none()
                || note.as_deref().unwrap_or(&edit.original) != input.as_ref()
            {
                return;
            }
        } else if editing {
            let Some(edit) = &self.shelf.edit else { return };
            if edit.annotation.is_some() { return; }
            let (slot, text, mode) = match &action {
                Some(ShelfChange::EditSaved { id, text, mode }) => (Some(id), text, mode),
                Some(ShelfChange::SaveProjectDraft(text, mode)) if new_owner => (None, text, mode),
                _ => return,
            };
            if slot != edit.slot.as_ref()
                || text.as_str() != self.shelf.input.read(cx).value().as_ref()
                || mode != &self.shelf.mode
            {
                return;
            }
        }
        let moving = matches!(action, Some(ShelfChange::MoveProjectDraft { .. }));
        if let Some(ShelfChange::MoveProjectDraft { task }) = &action {
            if self.shelf.move_review.as_ref() != Some(task)
                || selected.task_id.as_ref() != Some(task)
                || !new_owner
            {
                return;
            }
        }
        let message = match &action {
            Some(ShelfChange::MoveProjectDraft { .. }) => {
                "Project draft moved to the selected chat. Nothing was sent."
            }
            Some(ShelfChange::RemoveProjectImage { .. }) => "Screenshot removed from the new-chat draft.",
            Some(ShelfChange::ChangeProjectAnnotation { note: None, .. }) => "Browser annotation removed from the new-chat draft.",
            Some(ShelfChange::ChangeProjectAnnotation { .. }) => "Browser annotation updated. Nothing was sent.",
            Some(ShelfChange::AttachProjectFile { .. }) => "File attached to the new-chat draft.",
            Some(ShelfChange::RemoveProjectFile { .. }) => "File detached. The project file is unchanged.",
            Some(ShelfChange::Park) => "Draft saved for later.",
            Some(ShelfChange::SaveCopy) => "Project prompt saved as a reusable copy. The draft is unchanged.",
            Some(ShelfChange::SaveProjectDraft(..)) => "Project draft updated.",
            Some(ShelfChange::EditSaved { .. }) => {
                "Saved prompt updated. The current draft is unchanged."
            }
            Some(ShelfChange::Restore(_)) => "Draft restored. Nothing was sent.",
            Some(ShelfChange::AppendText(_)) => "Text appended. The saved prompt is unchanged. Nothing was sent.",
            Some(ShelfChange::Remove(_)) => "Saved prompt removed.",
            None => "",
        };
        let new_owner = new_owner && !moving;
        let show_composer = moving || !new_owner
            && matches!(action, Some(ShelfChange::Restore(_) | ShelfChange::AppendText(_)));
        if !editing {
            self.shelf.edit = None;
        }
        if self.shelf.selected.as_ref() != Some(&selected) || self.shelf.new_owner != new_owner {
            self.shelf.prompt_page = 0;
            self.shelf
                .search
                .update(cx, |i, cx| i.set_value(String::new(), w, cx));
        }
        self.shelf.file_picker = matches!(
            action,
            Some(ShelfChange::AttachProjectFile { .. } | ShelfChange::RemoveProjectFile { .. })
        );
        self.shelf.file_page = false;
        self.shelf.file_remove = None;
        self.shelf.image_remove = None;
        self.shelf.image_preview = None;
        self.shelf.saved_preview = None;
        self.shelf.selected = Some(selected.clone());
        let view = self.shelf.current.take();
        let profile = self.saved.profile.clone();
        self.shelf.new_owner = new_owner;
        self.section = Section::PromptShelf;
        self.loading = true;
        self.shelf.remove = None;
        self.shelf.move_review = None;
        let writing = action.is_some();
        self.shelf.writing = writing;
        self.shelf.status = "Reading saved prompts…".into();
        let owner = selected.clone();
        let op = cx.background_executor().spawn(async move {
            let deadline = || Instant::now() + Duration::from_secs(6);
            if let Some(action) = action {
                view.ok_or(ColdComposerError::Stale)?
                    .change(action, deadline())?;
            }
            let active = selected.task_id.as_deref();
            OrdinarySavedShelf::open(
                profile,
                &selected.project_id,
                active,
                if new_owner { None } else { active },
                deadline(),
            )
            .map_err(|e| {
                if writing {
                    ColdComposerError::Unknown
                } else {
                    e
                }
            })
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = op.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.loading = false;
                this.shelf.writing = false;
                if this.selected.as_ref() != Some(&owner) || this.saved.sidebar.active.as_ref() != Some(&owner) {
                    this.shelf.current = None;
                    this.shelf.selected = None;
                    this.shelf.edit = None;
                    this.shelf.status = "Selection changed. Refresh saved prompts.".into();
                    cx.notify();
                    return;
                }
                match result {
                    Ok(view) => {
                        this.shelf.unknown = false;
                        this.shelf.edit = None;
                        if writing {
                            this.composer.detach();
                            this.prompt_queue.dismiss();
                        }
                        this.shelf.status = format!("{} saved prompts  {message}", view.entries.len());
                        if show_composer && this.section == Section::PromptShelf {
                            this.section = Section::Code;
                            this.status = message.into();
                            this.ensure_composer(window, cx);
                        } else {
                            this.shelf.current = Some(view);
                        }
                    }
                    Err(ColdComposerError::Stale) => {
                        this.shelf.status =
                            "The draft or shelf changed. Refresh saved prompts.".into()
                    }
                    Err(ColdComposerError::Unsupported) => {
                        this.shelf.status =
                            "This shelf could not be verified. It may contain an unsupported prompt or attachment, exceed 200 saved prompts, or exceed the size limit. No partial shelf is shown. Refresh to retry and check any previous operation.".into()
                    }
                    Err(ColdComposerError::Unknown) => {
                        this.shelf.unknown = true;
                        if writing {
                            this.composer.detach();
                            this.prompt_queue.dismiss();
                        }
                        this.shelf.status =
                            "The result is uncertain. Refresh saved prompts to verify the change."
                                .into();
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
    pub(super) fn saved_shelf_button(&self, busy: bool, cx: &mut Context<Self>) -> Div {
        div().child(
            Button::new("ordinary.saved.shelf")
                .label("Saved prompts")
                .on_activate(
                    busy || self.selected.is_none(),
                    cx.listener(|this, _, w, cx| this.open_saved_shelf(false, None, w, cx)),
                ),
        )
    }
    pub(super) fn render_saved_shelf(&self, busy: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let mut pane = div()
            .id("ordinary.saved.shelf-contents")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2();
        let new_owner = self.shelf.new_owner;
        if let Some(review) = &self.shelf.review {
            return pane.child(self.render_argument_review(review, cx));
        }
        let can_chat = self.selected.as_ref().is_some_and(|s| s.task_id.is_some());
        let nav = div()
            .flex()
            .gap_2()
            .flex_wrap()
            .child(
                Button::new("ordinary.saved.shelf-chat")
                    .label("Selected chat prompts")
                    .on_activate(
                        busy || !can_chat,
                        cx.listener(|this, _, w, cx| this.open_saved_shelf(false, None, w, cx)),
                    ),
            )
            .child(
                Button::new("ordinary.saved.shelf-new")
                    .label("Project new-chat prompts")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| this.open_saved_shelf(true, None, w, cx)),
                    ),
            )
            .child(
                Button::new("ordinary.saved.shelf-refresh")
                    .label("Refresh saved prompts")
                    .on_activate(
                        busy,
                        cx.listener(move |this, _, w, cx| {
                            this.open_saved_shelf(new_owner, None, w, cx)
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.saved.shelf-back")
                    .label("Back to chat")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, window, cx| {
                            if this.allow_native_navigation(window, cx) {
                                this.shelf.image_preview = None;
                                this.shelf.saved_preview = None;
                                this.section = Section::Code;
                                this.ensure_composer(window, cx);
                                cx.notify();
                            }
                        }),
                    ),
            );
        pane = pane
            .child(nav)
            .child(if new_owner {
                "Project new-chat prompts"
            } else {
                "Selected chat prompts"
            })
            .child(self.shelf.status.clone());
        let disabled = busy
            || self.shelf.unknown
            || self.shelf.current.is_none()
            || self.shelf.selected != self.selected
            || self.selected != self.saved.sidebar.active;
        if let Some(edit) = &self.shelf.edit {
            if let Some(annotation) = &edit.annotation {
                return pane.child(self.annotation_editor(edit, annotation, disabled, cx));
            }
            let text = self.shelf.input.read(cx).value().to_string();
            let mode = self.shelf.mode.clone();
            let size = text.encode_utf16().count();
            let saved = edit.slot.is_some();
            let invalid = size > 16000
                || text.contains('\0')
                || saved && !edit.attachments && text.trim().is_empty();
            let unchanged = edit.original == text && edit.mode == mode;
            if !busy && self.shelf.current.is_none() {
                pane = pane.child(
                    "Copy any edits you want to keep, discard them, then refresh saved prompts.",
                );
            }
            if edit.attachments {
                pane = pane.child("Files, screenshots and page annotations stay attached.");
            }
            if saved && !edit.attachments && text.trim().is_empty() {
                pane = pane.child("Enter text, or discard your edits and remove the saved prompt.");
            }
            if !saved && text.is_empty() && !edit.attachments && !unchanged {
                pane = pane.child("Saving an empty draft clears the project draft.");
            }
            return pane
                .child(format!(
                    "{} · {size} / 16,000",
                    if saved {
                        "Saved prompt"
                    } else {
                        "Project new-chat draft"
                    }
                ))
                .child(
                    Textarea::new(&self.shelf.input)
                        .aria_label(if saved {
                            "Saved prompt text"
                        } else {
                            "Project new-chat draft"
                        })
                        .disabled(busy),
                )
                .child(
                    Button::new("ordinary.saved.shelf-mode")
                        .label(if mode == "plan" {
                            "Draft mode · Plan"
                        } else {
                            "Draft mode · Chat"
                        })
                        .on_activate(
                            disabled,
                            cx.listener(|this, _, _, cx| {
                                this.shelf.mode = if this.shelf.mode == "plan" {
                                    "chat"
                                } else {
                                    "plan"
                                }
                                .into();
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.shelf-save-draft")
                        .label(if saved {
                            "Update saved prompt"
                        } else {
                            "Save new-chat draft"
                        })
                        .on_activate(
                            disabled || invalid || unchanged,
                            cx.listener(move |this, _, w, cx| {
                                let Some(edit) = &this.shelf.edit else { return };
                                let text = this.shelf.input.read(cx).value().to_string();
                                let mode = this.shelf.mode.clone();
                                let action = match &edit.slot {
                                    Some(id) => ShelfChange::EditSaved {
                                        id: id.clone(),
                                        text,
                                        mode,
                                    },
                                    None => ShelfChange::SaveProjectDraft(text, mode),
                                };
                                this.open_saved_shelf(new_owner, Some(action), w, cx);
                            }),
                        ),
                )
                .child(
                    Button::new("ordinary.saved.shelf-discard-draft")
                        .label(if saved {
                            "Discard prompt edits"
                        } else {
                            "Discard draft edits"
                        })
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.shelf.edit = None;
                                cx.notify();
                            }),
                        ),
                );
        }
        let Some(view) = &self.shelf.current else {
            return pane;
        };
        if let Some((slot, index, original, annotated, pixels)) = &self.shelf.saved_preview {
            if let Some((name, count)) = view.entries.iter().find(|e| !disabled && &e.id == slot)
                .and_then(|e| e.draft.images.get(*index).map(|name| (name, e.draft.images.len()))) {
                pane = pane.child(format!("{} · {}", if *original { "Original screenshot" } else { "Saved screenshot" }, name))
                    .child(div().w_full().h(px(400.)).child(img(pixels.clone()).size_full().object_fit(ObjectFit::Contain)));
                if count > 1 {
                    let key = slot.clone();
                    pane = pane.child(Self::screenshot_navigation(*index, count, busy, cx, move |this, index, cx| {
                        this.preview_shelf_image(Some(key.clone()), index, String::new(), false, cx);
                    }));
                }
                if *annotated {
                    let (key, n, next) = (slot.clone(), *index, !*original);
                    pane = pane.child(Button::new("ordinary.saved.preview-toggle")
                        .label(if next { "Show original screenshot" } else { "Show marked screenshot" })
                        .on_activate(false, cx.listener(move |this, _, _, cx| {
                            this.preview_shelf_image(Some(key.clone()), n, String::new(), next, cx)
                        })));
                }
            }
            return pane.child(Button::new("ordinary.saved.preview-hide").label("Back to saved prompts")
                .on_activate(busy, cx.listener(|this, _, _, cx| {
                    this.shelf.saved_preview = None;
                    cx.notify();
                })));
        }
        if view.staged {
            pane = pane.child(
                "Resolve the included recent excerpts before editing, saving or restoring prompts.",
            );
        }
        if view.entries.len() >= 20 {
            pane = pane.child(
                "The 20-slot saving limit is reached. You can still swap a saved prompt with the current draft.",
            );
        }
        if new_owner {
            let can_pick = view.project_draft_files().is_some() && !view.staged;
            if self.shelf.file_picker {
                return pane.child(self.project_shelf_file_picker(view, disabled || !can_pick, cx));
            }
            let media_disabled = disabled || !can_pick || self.shelf.move_review.is_some() || self.shelf.remove.is_some();
            pane = pane.child(self.project_shelf_images(view, media_disabled, cx));
            if self.shelf.image_remove.is_some() {
                return pane;
            }
            if view.draft.as_ref().is_some_and(|d| d.annotations > 0) {
                pane = pane.child(self.project_annotation_list(view, media_disabled, cx));
            }
            pane = pane.child(
                Button::new("ordinary.saved.shelf-files")
                    .label("New-chat draft files")
                    .on_activate(
                        disabled || !can_pick || self.shelf.move_review.is_some() || self.shelf.remove.is_some(),
                        cx.listener(|this, _, w, cx| {
                            if this.busy() || !this.shelf.new_owner || this.shelf.edit.is_some() {
                                return;
                            }
                            this.shelf.file_picker = true;
                            this.shelf.file_page = false;
                            this.shelf.file_remove = None;
                            this.shelf.file_search.update(cx, |i, cx| {
                                i.set_value(String::new(), w, cx);
                                i.focus(w, cx);
                            });
                            cx.notify();
                        }),
                    ),
            );
            if !can_pick {
                pane = pane.child("File selection is unavailable for this draft.");
            }
            pane = pane.child(
                Button::new("ordinary.saved.shelf-edit-draft")
                    .label("Edit new-chat draft")
                    .on_activate(
                        disabled,
                        cx.listener(|this, _, w, cx| this.edit_shelf_prompt(None, w, cx)),
                    ),
            );
        }
        if let Some(d) = &view.draft {
            pane = pane
                .child(format!("Current {} draft", d.mode))
                .child(describe(d))
                .child(
                    Button::new("ordinary.saved.shelf-park")
                        .label("Save draft for later")
                        .on_activate(
                            disabled
                                || view.entries.len() >= 20
                                || view.staged
                                || self.shelf.move_review.is_some(),
                            cx.listener(move |this, _, w, cx| {
                                this.open_saved_shelf(new_owner, Some(ShelfChange::Park), w, cx)
                            }),
                        ),
                );
        }
        if new_owner && view.draft.is_some() {
            pane = pane.child(Button::new("ordinary.saved.shelf-copy-template")
                .label("Save reusable project prompt copy")
                .on_activate(disabled || view.entries.len() >= 20 || view.staged,
                    cx.listener(|this, _, w, cx| {
                        this.open_saved_shelf(true, Some(ShelfChange::SaveCopy), w, cx);
                    })));
        }
        if let Some((id, title)) = view.project_draft_recipient() {
            let task = id.to_owned();
            let reviewed = self.shelf.move_review.as_ref() == Some(&task);
            if reviewed {
                return pane.child(format!(
                    "Move the draft above, including its attachments, into “{title}”? This clears the project draft. Nothing will be sent."
                )).child(
                    Button::new("ordinary.saved.shelf-move-confirm")
                        .label("Confirm move to selected chat")
                        .on_activate(disabled, cx.listener(move |this, _, w, cx| {
                            this.open_saved_shelf(true, Some(ShelfChange::MoveProjectDraft { task: task.clone() }), w, cx);
                        })),
                ).child(
                    Button::new("ordinary.saved.shelf-move-cancel")
                        .label("Keep project draft")
                        .on_activate(busy, cx.listener(|this, _, _, cx| {
                            this.shelf.move_review = None;
                            cx.notify();
                        })),
                );
            }
            pane = pane.child(
                Button::new("ordinary.saved.shelf-move")
                    .label(format!("Move project draft to {title}…"))
                    .on_activate(
                        disabled,
                        cx.listener(move |this, _, _, cx| {
                            this.shelf.move_review = Some(task.clone());
                            this.shelf.remove = None;
                            cx.notify();
                        }),
                    ),
            );
        } else if new_owner && view.draft.is_some() {
            pane = pane.child("To move this draft, select an idle Muse chat in this project with no saved draft or pending excerpts.");
        }
        if view.entries.is_empty() {
            return pane.child("No saved prompts yet.");
        }
        pane = pane
            .child(
                "Restoring a saved prompt moves your current draft into its slot. Nothing is sent.",
            );
        if view.draft.is_some() {
            pane = pane.child("Appending adds only the saved text. Your draft keeps its mode and attachments. The saved prompt stays here.");
        }
        pane = pane.child(Input::new(&self.shelf.search).aria_label("Search saved prompts"));
        let query = self.shelf.search.read(cx).value().trim().to_lowercase();
        if !query.is_empty() {
            pane = pane.child(
                Button::new("ordinary.saved.shelf-search-clear")
                    .label("Clear search")
                    .on_activate(
                        busy,
                        cx.listener(|this, _, w, cx| {
                            this.shelf
                                .search
                                .update(cx, |input, cx| input.set_value(String::new(), w, cx));
                            this.shelf.remove = None;
                            cx.notify();
                        }),
                    ),
            );
        }
        let matched: Vec<_> = view.entries.iter().enumerate().filter(|(_, e)| {
            query.is_empty() || [&e.draft.mode, &e.draft.text]
                .into_iter().chain(&e.draft.files).chain(&e.draft.images)
                .any(|value| value.to_lowercase().contains(query.as_str()))
        }).collect();
        let (page, pages) = shelf_page(matched.len(), self.shelf.prompt_page);
        if pages > 1 {
            pane = pane.child(format!("Page {} of {} · {} matching saved prompts", page + 1, pages, matched.len()))
                .child(Button::new("ordinary.saved.shelf-previous-page").label("Previous prompts")
                    .on_activate(busy || page == 0, cx.listener(move |this, _, _, cx| {
                        this.shelf.prompt_page = page.saturating_sub(1);
                        this.shelf.remove = None;
                        cx.notify();
                    })))
                .child(Button::new("ordinary.saved.shelf-next-page").label("Next prompts")
                    .on_activate(busy || page + 1 >= pages, cx.listener(move |this, _, _, cx| {
                        this.shelf.prompt_page = page + 1;
                        this.shelf.remove = None;
                        cx.notify();
                    })));
        }
        for &(n, e) in matched.iter().skip(page * 20).take(20) {
            let id = e.id.clone();
            let restored = id.clone();
            let editing = id.clone();
            let removing = self.shelf.remove.as_ref() == Some(&id);
            let mut controls = div()
                .flex()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new(("ordinary.saved.shelf-edit", n))
                        .label("Edit saved prompt")
                        .on_activate(
                            disabled || view.staged || removing,
                            cx.listener(move |this, _, w, cx| {
                                this.edit_shelf_prompt(Some(editing.clone()), w, cx);
                            }),
                        ),
                )
                .child(
                    Button::new(("ordinary.saved.shelf-restore", n))
                        .label(if view.draft.is_some() {
                            "Swap with current draft"
                        } else {
                            "Restore draft"
                        })
                        .on_activate(
                            disabled || view.staged || removing,
                            cx.listener(move |this, _, w, cx| {
                                this.open_saved_shelf(
                                    new_owner,
                                    Some(ShelfChange::Restore(restored.clone())),
                                    w,
                                    cx,
                                )
                            }),
                        ),
                )
                .child(
                    Button::new(("ordinary.saved.shelf-remove", n))
                        .label(if removing {
                            "Confirm removal"
                        } else {
                            "Remove saved prompt"
                        })
                        .on_activate(
                            disabled,
                            cx.listener(move |this, _, w, cx| {
                                if removing {
                                    this.open_saved_shelf(
                                        new_owner,
                                        Some(ShelfChange::Remove(id.clone())),
                                        w,
                                        cx,
                                    );
                                } else {
                                    this.shelf.remove = Some(id.clone());
                                    cx.notify();
                                }
                            }),
                        ),
                );
            if !e.draft.text.trim().is_empty() {
                let empty = ParkedDraft { text: String::new(), mode: "chat".into(), files: vec![], images: vec![], annotations: 0 };
                let draft = view.draft.as_ref().unwrap_or(&empty);
                let had_draft = view.draft.is_some();
                let slot = e.id.clone();
                let owner = self.selected.clone();
                let source = e.draft.text.clone();
                let target = draft.text.clone();
                let fits = draft.with_appended_text(&e.draft).is_some();
                controls = controls.child(
                    Button::new(("ordinary.saved.shelf-append", n))
                        .label(if !fits {
                            "Append exceeds 16,000 characters"
                        } else if arguments::has_arguments(&source) {
                            "Append unfilled template text"
                        } else {
                            "Append text to draft"
                        })
                        .on_activate(
                            disabled || !fits || self.available_saved_text(&slot).is_none(),
                            cx.listener(move |this, _, w, cx| {
                                if this.selected == owner
                                    && this.shelf.new_owner == new_owner
                                    && this.available_saved_text(&slot) == Some(source.as_str())
                                    && this.shelf.current.as_ref().is_some_and(|s| match &s.draft {
                                        Some(d) => had_draft && d.text == target,
                                        None => !had_draft,
                                    })
                                {
                                    this.open_saved_shelf(
                                        new_owner, Some(ShelfChange::AppendText(slot.clone())), w, cx,
                                    );
                                }
                            }),
                        ),
                );
            }
            if arguments::has_arguments(&e.draft.text) {
                let slot = e.id.clone();
                let owner = self.selected.clone();
                let template = e.draft.text.clone();
                controls = controls.child(
                    Button::new(("ordinary.saved.fill", n))
                        .label("Fill arguments")
                        .on_activate(
                            disabled || view.staged || self.shelf.remove.is_some() || self.shelf.image_preview.is_some(),
                            cx.listener(move |this, _, w, cx| {
                                if this.selected == owner
                                    && this.shelf.new_owner == new_owner
                                    && this.available_saved_text(&slot) == Some(template.as_str())
                                    && this.shelf.review.is_none()
                                {
                                    this.start_argument_review(slot.clone(), w, cx);
                                }
                            }),
                        ),
                );
            }
            for (index, name) in e.draft.images.iter().enumerate() {
                let key = e.id.clone();
                controls = controls.child(Button::new(("ordinary.saved.preview", index * 200 + n))
                    .label(format!("Preview {}", name))
                    .on_activate(disabled || removing, cx.listener(move |this, _, _, cx| {
                        this.preview_shelf_image(Some(key.clone()), index, String::new(), false, cx)
                    })));
            }
            if removing {
                controls = controls.child(
                    Button::new(("ordinary.saved.shelf-keep", n))
                        .label("Keep saved prompt")
                        .on_activate(
                            busy,
                            cx.listener(|this, _, _, cx| {
                                this.shelf.remove = None;
                                cx.notify();
                            }),
                        ),
                );
            }
            pane = pane
                .child(format!(
                    "{}. {} · {} files · {} screenshots",
                    n + 1,
                    if e.draft.mode == "plan" {
                        "Plan"
                    } else {
                        "Chat"
                    },
                    e.draft.files.len(),
                    e.draft.images.len()
                ))
                .child(describe(&e.draft))
                .child(controls);
        }
        if matched.is_empty() {
            pane = pane.child("No saved prompts match this search.");
        }
        pane
    }
}
