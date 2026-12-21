use super::*;
use musebench_platform::ordinary_profile::DraftFileRow;
use std::sync::Arc;
use std::collections::{BTreeMap, BTreeSet};

struct Note {
    label: String,
    original: String,
    displayed: String,
    styles: bool,
    overhead: usize,
    removed: bool,
    input: Entity<TextareaState>,
    keys: InputKeys,
    _change: Subscription,
}
pub(super) struct Attachments {
    original: Vec<DraftFileRow>,
    files: Vec<Option<DraftFileRow>>,
    choices: Vec<DraftFileRow>,
    sizes: BTreeMap<String, usize>,
    picker: Option<(usize, usize)>,
    notes: Vec<Note>,
    screenshots: Vec<String>,
    remove_images: BTreeSet<usize>,
    token: Arc<()>,
}
enum Action {
    Pick(Option<(usize, usize)>),
    Set(usize, Option<DraftFileRow>),
    RemoveNote(usize),
    PreviewImage(usize),
    ToggleImage(usize),
}
impl Attachments {
    pub(super) fn open(
        queue: &SavedQueue,
        item: &str,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Self> {
        let (original, choices, annotations) = queue.reviewed_prompt_attachments(item)?;
        let (sizes, overheads) = queue.reviewed_prompt_sizes(item)?;
        if overheads.len() != annotations.len() { return None; }
        let mut notes = Vec::new();
        for ((label, note, styles), &overhead) in annotations.iter().zip(overheads) {
            let input = cx.new(|cx| {
                TextareaState::new(w, cx)
                    .auto_grow(2, 4)
                    .placeholder("Page annotation")
            });
            input.update(cx, |field, cx| field.set_value(note.clone(), w, cx));
            let change = cx.subscribe_in(&input, w, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    cx.notify();
                }
            });
            let keys = InputKeys::new(&input, w, cx, |view, input, key, w, cx| {
                if view.section != Section::Code
                    || view.busy()
                    || !view.prompt_queue.visible
                    || view.prompt_queue.image.is_some()
                    || view.closing
                    || view.organizing()
                    || view.gallery.open()
                    || view.session_browser_open()
                    || view.plan.open()
                    || view.project_preview.active()
                    || view.workspace_tools_open()
                    || view.feedback.is_some()
                    || !view
                        .prompt_queue
                        .edit
                        .as_ref()
                        .and_then(|e| e.attachments.as_ref())
                        .is_some_and(|a| a.notes.iter().any(|n| &n.input == input && !n.removed))
                {
                    return false;
                }
                match edit_key(key) {
                    Some(EditKey::Save) => view.save_queue_prompt(w, cx),
                    Some(EditKey::Discard) => view.discard_queue_prompt(w, cx),
                    None => return false,
                }
                true
            });
            notes.push(Note {
                label: label.clone(),
                original: note.clone(),
                displayed: input.read(cx).value().to_string(),
                styles: *styles,
                overhead,
                removed: false,
                input,
                keys,
                _change: change,
            });
        }
        Some(Self {
            original: original.to_vec(),
            files: original.iter().cloned().map(Some).collect(),
            choices: choices.to_vec(),
            sizes: sizes.clone(),
            picker: None,
            notes,
            screenshots: queue.reviewed_prompt_screenshots(item)?.to_vec(),
            remove_images: BTreeSet::new(),
            token: Arc::new(()),
        })
    }
    pub(super) fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.notes.iter().any(|n| n.keys.composing(&n.input, w, cx))
    }
    pub(super) fn removes_image(&self, index: usize) -> bool {
        self.remove_images.contains(&index)
    }
    pub(super) fn pending(&self) -> bool {
        self.notes.iter().any(|n| n.keys.pending())
    }
    pub(super) fn focused(&self, w: &Window, cx: &Context<OrdinaryStartupView>) -> bool {
        self.notes.iter().any(|n| n.input.read(cx).focus_handle(cx).is_focused(w))
    }
    pub(super) fn matches_submission(
        &self, files: &[Option<DraftFileRow>], notes: &[Option<String>], removed: &[usize],
        cx: &Context<OrdinaryStartupView>,
    ) -> bool {
        self.files.as_slice() == files && self.note_values(cx).as_slice() == notes
            && self.remove_images.iter().eq(removed.iter())
    }
    pub(super) fn changed(&self, cx: &Context<OrdinaryStartupView>) -> bool {
        !self.remove_images.is_empty() || self.files
            .iter()
            .zip(&self.original)
            .any(|(a, b)| a.as_ref() != Some(b))
            || self
                .notes
                .iter()
                .any(|n| n.removed || n.input.read(cx).value().as_ref() != n.displayed.as_str())
    }
    pub(super) fn valid(&self, cx: &Context<OrdinaryStartupView>) -> bool {
        self.issue(cx).is_none()
    }
    fn issue(&self, cx: &Context<OrdinaryStartupView>) -> Option<&'static str> {
        let mut paths = BTreeSet::new();
        let mut size = 0;
        for f in self.files.iter().flatten() {
            if !paths.insert(f.path.to_lowercase()) {
                return Some("A file is selected twice. Remove or replace one copy.");
            }
            if !self.choices.contains(f) {
                return Some("Replace or remove unavailable file versions before saving attachment changes.");
            }
            size += self.sizes[&f.path];
        }
        if size > 24_000 {
            return Some("Attached files exceed 24,000 characters with their references. Choose smaller files or remove one.");
        }
        let mut encoded = 2; // JSON array brackets
        let mut retained = 0;
        for (note, value) in self.notes.iter().zip(self.note_values(cx)) {
            let Some(text) = value else { continue };
            if text.contains('\0') || text.encode_utf16().count() > 4000 {
                return Some("Use up to 4,000 characters per annotation, without null characters.");
            }
            if !note.styles && (text.trim().is_empty()
                || text.trim_matches(|c: char| c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()).is_empty()) {
                return Some("Enter a comment or remove the empty annotation.");
            }
            encoded += usize::from(retained != 0) + note.overhead
                + serde_json::json!(text).to_string().encode_utf16().count();
            retained += 1;
        }
        (encoded > 20_000).then_some("Annotations exceed 20,000 characters including page details. Shorten a comment or remove an annotation.")
    }
    pub(super) fn action(
        &self,
        edit: &QueueEdit,
        text: String,
        cx: &Context<OrdinaryStartupView>,
    ) -> Change {
        Change::EditFiles {
            item: edit.id.clone(),
            text,
            mode: edit.mode.clone(),
            files: self.files.clone(),
            notes: self.note_values(cx),
            remove_images: self.remove_images.iter().copied().collect(),
        }
    }
    pub(super) fn note_values(&self, cx: &Context<OrdinaryStartupView>) -> Vec<Option<String>> {
        self.notes
            .iter()
            .map(|n| (!n.removed).then(|| {
                // A text control may normalize line endings on load. Keep
                // the exact persisted comment until that field is edited.
                let current = n.input.read(cx).value();
                if current.as_ref() == n.displayed.as_str() {
                    n.original.clone()
                } else {
                    current.to_string()
                }
            }))
            .collect()
    }
    fn button(
        &self,
        id: String,
        label: &str,
        disabled: bool,
        action: Action,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Button {
        let token = self.token.clone();
        Button::new(id).label(label.to_owned()).on_activate(
            disabled,
            cx.listener(move |view, _, w, cx| {
                if view.busy()
                    || view.closing
                    || view.organizing()
                    || view.gallery.open()
                    || view.session_browser_open()
                    || view.plan.open()
                    || view.workspace_tools_open()
                    || view.section != Section::Code
                    || !view.prompt_queue.visible
                    || view.prompt_queue.unknown
                    || view.prompt_queue.image.is_some()
                    || view.selected != view.saved.sidebar.active
                    || view.project_preview.active() || view.feedback.is_some()
                    || view.prompt_queue.composing(w, cx)
                {
                    return;
                }
                let Some(state) = view
                    .prompt_queue
                    .edit
                    .as_mut()
                    .and_then(|e| e.attachments.as_mut())
                else {
                    return;
                };
                if !Arc::ptr_eq(&state.token, &token) {
                    return;
                }
                state.token = Arc::new(());
                state.picker = None;
                match &action {
                    Action::PreviewImage(index) => {
                        let item = view.prompt_queue.edit.as_ref().map(|e| e.id.clone());
                        view.preview_queue_image(item, *index, false, cx);
                    }
                    Action::ToggleImage(index) => {
                        if !state.remove_images.insert(*index) { state.remove_images.remove(index); }
                    }
                    Action::Pick(picker) => state.picker = *picker,
                    Action::Set(slot, replacement) => state.files[*slot] = replacement.clone(),
                    Action::RemoveNote(index) => {
                        state.notes[*index].removed = !state.notes[*index].removed
                    }
                }
                cx.notify();
            }),
        )
    }
    pub(super) fn panel(&self, disabled: bool, cx: &mut Context<OrdinaryStartupView>) -> Div {
        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .id("ordinary.saved.queue.attachments")
            .max_h(px(260.))
            .overflow_y_scroll();
        if !self.screenshots.is_empty() {
            panel = panel.child("Screenshots · Removing a screenshot also removes its marks and comments from this prompt.");
        }
        for (index, label) in self.screenshots.iter().enumerate() {
            let number = index + 1;
            let removed = self.remove_images.contains(&index);
            let state = if removed { " · Removal pending" } else { "" };
            let toggle = if removed { "Undo removal of" } else { "Remove" };
            panel = panel.child(format!("{number} · {label}{state}"))
                .child(div().flex().flex_wrap().gap_2()
                    .child(self.button(format!("ordinary.saved.queue.image.{index}.preview"),
                        &format!("Preview screenshot {number}"), disabled, Action::PreviewImage(index), cx))
                    .child(self.button(format!("ordinary.saved.queue.image.{index}.toggle"),
                        &format!("{toggle} screenshot {number}"), disabled, Action::ToggleImage(index), cx)));
        }
        if !self.files.is_empty() {
            panel = panel
                .child("Project files · Removing a reference leaves the project file in place.");
        }
        for (i, (current, original)) in self.files.iter().zip(&self.original).enumerate() {
            let prefix = format!("ordinary.saved.queue.file.{i}");
            panel = panel.child(format!(
                "{} · {} · {}",
                i + 1,
                original.path,
                &original.hash[..12]
            ));
            if let Some(file) = current {
                if file != original {
                    panel =
                        panel.child(format!("Replace with {} · {}", file.path, &file.hash[..12]));
                }
                if !self.choices.contains(file) {
                    panel = panel.child("This version is unavailable. Replace or remove it to save attachment changes.");
                }
            } else {
                panel = panel.child("Removal pending");
            }
            let mut buttons = div().flex().flex_wrap().gap_2().child(self.button(
                format!("{prefix}.choose"),
                "Replace…",
                disabled,
                Action::Pick(Some((i, 0))),
                cx,
            ));
            if current.is_some() {
                buttons = buttons.child(self.button(
                    format!("{prefix}.remove"),
                    "Remove file",
                    disabled,
                    Action::Set(i, None),
                    cx,
                ));
            }
            if current.as_ref() != Some(original) {
                buttons = buttons.child(self.button(
                    format!("{prefix}.undo"),
                    "Undo",
                    disabled,
                    Action::Set(i, Some(original.clone())),
                    cx,
                ));
            }
            panel = panel.child(buttons);
            if let Some((_, offset)) = self.picker.filter(|(slot, _)| *slot == i) {
                let choices: Vec<_> = self
                    .choices
                    .iter()
                    .filter(|f| {
                        self.files.iter().enumerate().all(|(j, other)| {
                            other.as_ref().is_none_or(|o| {
                                if i == j {
                                    o != *f
                                } else {
                                    o.path.to_lowercase() != f.path.to_lowercase()
                                }
                            })
                        })
                    })
                    .collect();
                if choices.is_empty() {
                    panel = panel.child("No other verified files are available.");
                }
                for (j, file) in choices.iter().copied().enumerate().skip(offset).take(8) {
                    panel = panel.child(self.button(
                        format!("{prefix}.pick.{j}"),
                        &format!("{} · {}", file.path, &file.hash[..12]),
                        disabled,
                        Action::Set(i, Some(file.clone())),
                        cx,
                    ));
                }
                panel = panel.child(
                    div()
                        .flex()
                        .gap_2()
                        .flex_wrap()
                        .child(self.button(
                            format!("{prefix}.prev"),
                            "Previous",
                            disabled || offset == 0,
                            Action::Pick(Some((i, offset.saturating_sub(8)))),
                            cx,
                        ))
                        .child(self.button(
                            format!("{prefix}.next"),
                            "Next",
                            disabled || offset + 8 >= choices.len(),
                            Action::Pick(Some((i, offset + 8))),
                            cx,
                        ))
                        .child(self.button(
                            format!("{prefix}.close"),
                            "Close file list",
                            disabled,
                            Action::Pick(None),
                            cx,
                        )),
                );
            }
        }
        for (i, n) in self.notes.iter().enumerate() {
            let prefix = format!("ordinary.saved.queue.note.{i}");
            panel = panel.child(format!("Page annotation {} · {}", i + 1, n.label));
            if n.styles {
                panel = panel
                    .child("Removing this annotation also removes its requested style changes.");
            }
            if !n.removed {
                let count = n.input.read(cx).value().encode_utf16().count();
                panel = panel
                    .child(
                        n.keys.container().child(
                            Textarea::new(&n.input)
                                .accessibility_id(format!("{prefix}.text"))
                                .aria_label("Edit page annotation")
                                .readonly(disabled && !n.keys.pending()),
                        ),
                    )
                    .child(format!("{count} / 4,000"));
            }
            panel = panel.child(self.button(
                format!("{prefix}.remove"),
                if n.removed {
                    "Undo removal"
                } else {
                    "Remove annotation"
                },
                disabled,
                Action::RemoveNote(i),
                cx,
            ));
        }
        let mut section = div().child(panel);
        if !self.remove_images.is_empty() {
            let numbers = self.remove_images.iter().map(|n| (n + 1).to_string())
                .collect::<Vec<_>>().join(", ");
            section = section.child(format!("Screenshots to remove on save · {numbers}"));
        }
        if self.changed(cx) {
            if let Some(issue) = self.issue(cx) {
                section = section.child(issue);
            }
        }
        section
    }
}
