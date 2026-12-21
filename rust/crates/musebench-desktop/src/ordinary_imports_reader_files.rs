//! Search verified attachment metadata within one open chat. References are
//! message/file positions, so repeated names never resolve to another file.
use super::*;
use crate::ordinary_startup_view::import_review::attachments::Action as FileAction;

const PAGE: usize = 8;

pub(super) struct Directory {
    query: Query,
    start: usize,
    visible: bool,
    revision: u64,
}

impl Directory {
    fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let input = cx.new(|cx| InputState::new(w, cx)
            .placeholder("Find a filename or SHA-256")
            .validate(|s, _| s.len() <= 512 && !s.chars().any(char::is_control)));
        let watch = cx.subscribe_in(&input, w, |view, field, event, _, cx| {
            if !matches!(event, InputEvent::Change) || !view.imports_current(view.imports.generation) {
                return;
            }
            let Some(dir) = view.imports.reading.as_mut().and_then(|r| r.files.as_mut())
                .filter(|d| d.query.0.entity_id() == field.entity_id()) else { return; };
            dir.start = 0;
            dir.revision = dir.revision.wrapping_add(1);
            cx.notify();
        });
        Self { query: (input, watch), start: 0, visible: false, revision: 0 }
    }

    pub(super) fn dismiss(&mut self) {
        self.visible = false;
        self.revision = self.revision.wrapping_add(1);
    }
}

fn matching_files(chat: &SavedImportedChat, query: &str) -> Vec<(usize, usize)> {
    let needle = query.trim().to_lowercase();
    let mut found = Vec::new();
    for (message, row) in chat.messages.iter().enumerate() {
        for (file, attachment) in row.attachments.iter().enumerate() {
            if needle.is_empty() || attachment.name().to_lowercase().contains(&needle)
                || attachment.sha256().contains(&needle)
            {
                found.push((message, file));
            }
        }
    }
    found
}

impl Reading {
    pub(super) fn file_directory(
        &self, serial: u64, busy: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let visible = self.files.as_ref().is_some_and(|d| d.visible);
        let revision = self.files.as_ref().map_or(0, |d| d.revision);
        let mut panel = div().flex().flex_col().flex_shrink_0().gap_1()
            .child(Button::new("ordinary.imports.files.toggle")
                .label(if visible { "Hide attachment list" } else { "Browse all attachments" })
                .on_activate(busy, cx.listener(move |view, _, w, cx| {
                    if !view.imports_current(serial) { return; }
                    let Some(reader) = view.imports.reading.as_mut() else { return; };
                    let dir = reader.files.get_or_insert_with(|| Directory::new(w, cx));
                    if dir.revision != revision { return; }
                    dir.dismiss();
                    if !visible {
                        dir.visible = true;
                        dir.query.0.read(cx).focus_handle(cx).focus(w, cx);
                    }
                    cx.notify();
                })));
        let Some(dir) = self.files.as_ref().filter(|d| d.visible) else { return panel; };
        let query = dir.query.0.read(cx).value();
        let results = matching_files(&self.chat, query.as_ref());
        let total = results.len();
        let start = dir.start.min(total.saturating_sub(1) / PAGE * PAGE);
        let end = (start + PAGE).min(total);
        panel = panel.child(Input::new(&dir.query.0).aria_label("Find an attachment in this conversation")
            .disabled(busy));
        if !query.is_empty() {
            panel = panel.child(Button::new("ordinary.imports.files.clear").label("Clear file search")
                .on_activate(busy, cx.listener(move |view, _, w, cx| {
                    if !view.imports_current(serial) { return; }
                    let Some(dir) = view.imports.reading.as_mut().and_then(|r| r.files.as_mut())
                        .filter(|d| d.visible && d.revision == revision) else { return; };
                    if dir.query.0.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) {
                        return;
                    }
                    dir.start = 0;
                    dir.revision = dir.revision.wrapping_add(1);
                    dir.query.0.update(cx, |field, cx| field.set_value("", w, cx));
                    dir.query.0.read(cx).focus_handle(cx).focus(w, cx);
                    cx.notify();
                })));
        }
        if total == 0 {
            return panel.child(line("ordinary.imports.files.count", "No matching attachments.".into()));
        }
        panel = panel.child(line("ordinary.imports.files.count",
            format!("Attachments {}–{end} of {total}", start + 1)));
        if total > PAGE {
            let mut pages = div().flex().flex_wrap().gap_1();
            for (id, label, target) in [
                ("ordinary.imports.files.previous", "Previous files", start.checked_sub(PAGE)),
                ("ordinary.imports.files.next", "Next files", (end < total).then_some(end)),
            ] {
                pages = pages.child(Button::new(id).label(label).on_activate(busy || target.is_none(),
                    cx.listener(move |view, _, _, cx| {
                        if !view.imports_current(serial) { return; }
                        let Some(dir) = view.imports.reading.as_mut().and_then(|r| r.files.as_mut())
                            .filter(|d| d.visible && d.revision == revision) else { return; };
                        let Some(target) = target else { return; };
                        dir.start = target;
                        dir.revision = dir.revision.wrapping_add(1);
                        cx.notify();
                    })));
            }
            panel = panel.child(pages);
        }
        for &(message, index) in &results[start..end] {
            let row = &self.chat.messages[message];
            let file = &row.attachments[index];
            let id = SharedString::from(format!("ordinary.imports.files.view.{message}.{index}"));
            let label = format!("View {} · message {} · file {}",
                plain(file.name(), 48), message + 1, index + 1);
            let details = format!("{} · {} bytes · SHA-256 {}…",
                role(row), file.bytes().len(), file.sha256().chars().take(12).collect::<String>());
            panel = panel.child(div().flex().flex_col().gap_1().flex_shrink_0()
                .child(Button::new(id).label(label).on_activate(busy,
                cx.listener(move |view, _, w, cx| {
                    if !view.imports_current(serial) { return; }
                    let Some(reader) = view.imports.reading.as_ref() else { return; };
                    let Some(dir) = reader.files.as_ref().filter(|d| d.visible && d.revision == revision)
                        else { return; };
                    if dir.query.0.update(cx, |field, cx| field.marked_text_range(w, cx).is_some()) {
                        return;
                    }
                    // A file on the current message should leave its selection intact.
                    if message != reader.current {
                        view.move_imported_message(serial, message, None, w, cx);
                    } else {
                        if let Some(dir) = view.imports.reading.as_mut().and_then(|r| r.files.as_mut()) {
                            dir.dismiss();
                        }
                        view.imports.generation = serial.wrapping_add(1);
                    }
                    let Some(reader) = view.imports.reading.as_mut().filter(|r| r.current == message)
                        else { return; };
                    let files = &reader.chat.messages[message].attachments;
                    reader.viewer.apply(files, FileAction::Open(index), cx);
                }))).child(div().text_sm().child(details)));
        }
        panel
    }
}
