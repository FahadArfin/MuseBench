//! Document-wide paper settings. Keep the draft open through validation and
//! save failures so the user can adjust dimensions without losing their text.
use super::*;
use gpui_kit::component::{Selectable, input::{Textarea, TextareaState}};
use musebench_core::work::creative_edit::{
    CreativeChange,
    controls::document::page::{Settings, paper_size},
};
use musebench_platform::ordinary_profile::WorkSaveError;

pub(in super::super) struct PageEditor {
    item: String,
    revision: u64,
    original: Settings,
    inputs: [Entity<InputState>; 6],
    header: Entity<TextareaState>,
    footer: Entity<TextareaState>,
    numbers: bool,
    language: Entity<InputState>,
    _changes: Vec<Subscription>,
}

#[derive(Clone, Copy)]
enum Command {
    Paper([f64; 2]),
    Landscape(bool),
    Margins(f64),
    ToggleNumbers,
    Reset,
    Copy,
    Save { preview: bool },
    Discard,
}

fn dimensions(page: &Settings) -> [f64; 6] {
    [page.width, page.height, page.top, page.right, page.bottom, page.left]
}

fn number(value: f64) -> String {
    let text = value.to_string();
    if text.len() <= 24 { text } else { format!("{value:e}") }
}

pub(super) fn open_button(
    page: &Settings, busy: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Button {
    let label = format!("Page settings · {} × {} pt", page.width, page.height);
    Button::new("work.document.page.open").label(label).on_activate(
        busy,
        cx.listener(|view, _, window, cx| {
            let work = &mut view.work;
            if work.busy || work.fenced || work.has_unsaved() { return; }
            let Some((item, revision, read)) = &work.selected else { return };
            let Some(document) = read.controls.document.as_ref() else { return };
            let Some(editor) = PageEditor::open(item, *revision, &document.page, window, cx) else {
                work.notice = Some("The original settings cannot be displayed without changing them.".into());
                cx.notify();
                return;
            };
            let panel = work.objects.get_or_insert_with(|| Panel::open(false, window, cx));
            panel.rich = Some(Editor::Page(Box::new(editor)));
            work.notice = None;
            cx.notify();
        }),
    )
}

impl PageEditor {
    fn open(
        item: &str, revision: u64, page: &Settings, window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Option<Self> {
        let mut changes = Vec::new();
        let inputs = dimensions(page).map(|value| {
            let input = cx.new(|cx| {
                InputState::new(window, cx).validate(|s, _| {
                    s.len() <= 32 && s.bytes().all(|b| {
                        b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E')
                    })
                })
            });
            input.update(cx, |field, cx| field.set_value(number(value), window, cx));
            changes.push(cx.subscribe_in(&input, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }));
            input
        });
        let header = rich::input(&page.header, 1, "Optional header", window, cx)?;
        let footer = rich::input(&page.footer, 1, "Optional footer", window, cx)?;
        for text in [&header, &footer] {
            changes.push(cx.subscribe_in(text, window, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            }));
        }
        let language = cx.new(|cx| InputState::new(window, cx).validate(|s, _| s.len() <= 24));
        language.update(cx, |field, cx| field.set_value(page.language.clone().unwrap_or_default(), window, cx));
        changes.push(cx.subscribe_in(&language, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) { cx.notify(); }
        }));
        let editor = Self {
            item: item.to_owned(), revision, original: page.clone(), inputs,
            header, footer, numbers: page.numbers, language, _changes: changes,
        };
        (editor.settings(cx).ok().as_ref() == Some(page)).then_some(editor)
    }

    fn composing(&self, window: &mut Window, cx: &mut App) -> bool {
        self.language.update(cx, |input, cx| input.marked_text_range(window, cx).is_some()) ||
        self.inputs.iter().any(|field| {
            field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
        }) || [&self.header, &self.footer].into_iter().any(|field| {
            field.update(cx, |input, cx| input.marked_text_range(window, cx).is_some())
        })
    }

    fn parsed(&self, idx: usize, cx: &App) -> Option<f64> {
        self.inputs[idx].read(cx).value().parse::<f64>().ok().filter(|v| v.is_finite())
    }

    fn settings(&self, cx: &App) -> Result<Settings, &'static str> {
        let next = Settings {
            width: self.parsed(0, cx).ok_or("Enter a numeric page width.")?,
            height: self.parsed(1, cx).ok_or("Enter a numeric page height.")?,
            top: self.parsed(2, cx).ok_or("Enter a numeric top margin.")?,
            right: self.parsed(3, cx).ok_or("Enter a numeric right margin.")?,
            bottom: self.parsed(4, cx).ok_or("Enter a numeric bottom margin.")?,
            left: self.parsed(5, cx).ok_or("Enter a numeric left margin.")?,
            header: self.header.read(cx).value().to_string(),
            footer: self.footer.read(cx).value().to_string(),
            numbers: self.numbers,
            language: {
                let value = self.language.read(cx).value().to_string();
                if value.is_empty() { None } else { Some(value) }
            },
        };
        next.validate()?;
        Ok(next)
    }

    fn set_numbers(&self, start: usize, values: &[f64], window: &mut Window, cx: &mut App) {
        for (input, &value) in self.inputs[start..].iter().zip(values) {
            input.update(cx, |field, cx| field.set_value(number(value), window, cx));
        }
    }

    fn copy(&self, cx: &mut App) {
        let [width, height, top, right, bottom, left] =
            std::array::from_fn(|i| self.inputs[i].read(cx).value().to_string());
        let text = format!(
            "Paper {width} × {height} pt\nMargins in points (top, right, bottom, left) {top}, {right}, {bottom}, {left}\nHeader\n{}\nFooter\n{}\nPage numbers {}",
            self.header.read(cx).value(), self.footer.read(cx).value(),
            if self.numbers { "on" } else { "off" },
        );
        cx.write_to_clipboard(ClipboardItem::new_string(text));
    }

    fn dispatch(
        view: &mut OrdinaryStartupView, command: Command, field: EntityId, window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let work = &mut view.work;
        if work.busy || work.edit.is_some()
            || (work.fenced && !matches!(command, Command::Copy | Command::Discard))
        {
            return;
        }
        let Some(panel) = &mut work.objects else { return };
        let Some(Editor::Page(editor)) = &mut panel.rich else { return };
        if editor.header.entity_id() != field || editor.composing(window, cx) { return; }
        match command {
            Command::Discard => panel.rich = None,
            Command::Copy => editor.copy(cx),
            Command::Paper(size) => editor.set_numbers(0, &size, window, cx),
            Command::Margins(value) => editor.set_numbers(2, &[value; 4], window, cx),
            Command::Landscape(landscape) => {
                if let (Some(w), Some(h)) = (editor.parsed(0, cx), editor.parsed(1, cx)) {
                    if (w > h) != landscape {
                        editor.set_numbers(0, &[h, w], window, cx);
                    }
                }
            }
            Command::ToggleNumbers => editor.numbers = !editor.numbers,
            Command::Reset => {
                editor.set_numbers(0, &dimensions(&editor.original), window, cx);
                editor.header.update(cx, |input, cx| input.set_value(editor.original.header.clone(), window, cx));
                editor.footer.update(cx, |input, cx| input.set_value(editor.original.footer.clone(), window, cx));
                editor.numbers = editor.original.numbers;
                editor.language.update(cx, |input, cx| input.set_value(
                    editor.original.language.clone().unwrap_or_default(), window, cx));
                work.notice = None;
            }
            Command::Save { preview } => {
                let Some((id, revision, read)) = &work.selected else { return };
                if *id != editor.item || *revision != editor.revision || read.kind != "document" {
                    return;
                }
                let Ok(edit) = editor.settings(cx).and_then(|next| editor.original.edit(next)) else {
                    cx.notify();
                    return;
                };
                let action = Action::Document(Change::Page(Box::new(edit)));
                if !action.permitted(&read.controls) { return; }
                let item = id.clone();
                let previous = *revision;
                let title = read.title.clone();
                let inspector = read.paragraph_page;
                let owner = work.owner.clone();
                let generation = work.generation;
                let package = view.saved.inputs.work_package();
                work.busy = true;
                work.notice = Some("Checking the new page layout and saving…".into());
                let job = cx.background_executor().spawn(async move {
                    let mut guard = owner.try_lock().map_err(|error| match error {
                        std::sync::TryLockError::WouldBlock => WorkSaveError::Rejected,
                        std::sync::TryLockError::Poisoned(_) => WorkSaveError::Unknown,
                    })?;
                    let library = guard.as_mut().ok_or(WorkSaveError::Rejected)?;
                    let saved = library.edit_creative(
                        &package, &item, previous, CreativeChange::Manage(&action),
                    )?;
                    let opened = library.open_written(&saved, &title, "document").and_then(|doc| {
                        if inspector == 0 || preview {
                            Ok(doc)
                        } else {
                            library.document(&saved.item_id, saved.revision, 0, inspector)
                        }
                    });
                    Ok::<_, WorkSaveError>((saved, opened))
                });
                cx.spawn(async move |view, cx| {
                    let result = job.await;
                    let _ = view.update(cx, |view, cx| {
                        let work = &mut view.work;
                        if work.generation != generation { return; }
                        work.busy = false;
                        match result {
                            Ok((saved, opened)) => {
                                work.notice = Some(format!("Page settings saved in revision {}.", saved.revision));
                                work.versions = None;
                                work.media_sources = None;
                                if let Some(panel) = &mut work.objects {
                                    let selection = panel.layer.take();
                                    let field_page = panel.field_page;
                                    panel.reset_selection();
                                    if !preview && opened.as_ref().ok().and_then(|d| d.controls.document.as_ref())
                                        .is_some_and(|d| d.blocks.iter().any(|b| Some(&b.id) == selection.as_ref()))
                                    {
                                        panel.layer = selection;
                                        panel.field_page = field_page;
                                    }
                                }
                                if let Ok(read) = opened {
                                    work.selected = Some((saved.item_id.clone(), saved.revision, read));
                                    if preview {
                                        work.request(Request::Paper {
                                            item: saved.item_id, revision: saved.revision, index: 0,
                                        }, cx);
                                    }
                                } else {
                                    work.selected = None;
                                    work.request(Request::Library(None), cx);
                                }
                            }
                            Err(WorkSaveError::Unknown) => {
                                work.fenced = true;
                                work.notice = Some("The save could not be confirmed. Copy the settings before reopening the workspace.".into());
                            }
                            Err(_) => {
                                work.notice = Some("The settings were kept. Check whether blocks fit the new page and the saved revision is current.".into());
                            }
                        }
                        cx.notify();
                    });
                }).detach();
            }
        }
        cx.notify();
    }

    fn button(
        &self, id: impl Into<ElementId>, label: impl Into<SharedString>, command: Command,
        disabled: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Button {
        let field = self.header.entity_id();
        Button::new(id).label(label).on_activate(disabled,
            cx.listener(move |view, _, window, cx| Self::dispatch(view, command, field, window, cx)))
    }

    fn preview(page: &Settings) -> Div {
        let scale = 156.0 / page.width.max(page.height);
        let screen = |value: f64| px((value * scale) as f32);
        let [w, h] = page.content_size();
        let summary = format!("Content area  {w:.2} × {h:.2} pt");
        let sketch = div().relative().flex_shrink_0()
            .w(screen(page.width)).h(screen(page.height))
            .bg(rgb(0xffffff)).border_1().border_color(rgb(0x9ca3af))
            .child(div().absolute().left(screen(page.left)).top(screen(page.top))
                .w(screen(w)).h(screen(h)).bg(rgb(0xe4ecff))
                .border_1().border_color(rgb(0x4d68ad)));
        div().flex().items_center().flex_wrap().gap_3()
            .child(sketch)
            .child(div().flex().flex_col().gap_1()
                .child(div().child(summary))
                .child(div().text_sm().child("Blue shows the space inside the margins."))
                .child(div().text_sm().child("Save and preview to see the document on the new paper.")))
    }

    pub(super) fn render(
        &self, busy: bool, fenced: bool, cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let blocked = busy || fenced;
        let row = || div().flex().flex_wrap().items_center().gap_2();
        let draft = self.settings(cx);
        let changed = draft.as_ref().is_ok_and(|next| next != &self.original);
        let size = self.parsed(0, cx).zip(self.parsed(1, cx));
        let mut paper = row();
        for (i, name) in ["A4", "Letter"].into_iter().enumerate() {
            if let Some([w, h]) = paper_size(name) {
                let landscape = size.is_some_and(|(width, height)| width > height);
                let preset = if landscape { [h, w] } else { [w, h] };
                let selected = size == Some((preset[0], preset[1]));
                paper = paper.child(self.button(
                    ("work.document.page.paper", i), name, Command::Paper(preset),
                    blocked || selected, cx,
                ).selected(selected));
            }
        }
        for (i, (name, landscape)) in [("Portrait", false), ("Landscape", true)].into_iter().enumerate() {
            let selected = size.is_some_and(|(w, h)| w != h && (w > h) == landscape);
            paper = paper.child(self.button(
                ("work.document.page.orientation", i), name, Command::Landscape(landscape),
                blocked || selected || size.is_none_or(|(w, h)| w == h), cx,
            ).selected(selected));
        }
        let mut dimensions = row();
        let mut margins = row();
        for (i, label) in ["Width", "Height", "Top margin", "Right margin", "Bottom margin", "Left margin"]
            .into_iter().enumerate()
        {
            let input = div().flex().flex_col().gap_1().w(px(126.))
                .child(div().text_sm().child(label))
                .child(Input::new(&self.inputs[i])
                    .aria_label(format!("{label} in points")).disabled(blocked));
            if i < 2 { dimensions = dimensions.child(input); }
            else { margins = margins.child(input); }
        }
        let mut presets = row();
        for (i, (label, value)) in [
            ("Narrow · 36 pt", 36.0), ("Standard · 54 pt", 54.0), ("Wide · 72 pt", 72.0),
        ].into_iter().enumerate() {
            let selected = (2..6).all(|idx| self.parsed(idx, cx) == Some(value));
            presets = presets.child(self.button(
                ("work.document.page.margins", i), label, Command::Margins(value),
                blocked || selected, cx,
            ).selected(selected));
        }
        let language = self.language.read(cx).value().to_string();
        let mut body = div().flex().flex_col().gap_2().min_w_0()
            .child(div().text_lg().child("Page settings"))
            .child(div().text_sm().child("Applies to every page. Measurements are in points (72 pt = 1 inch)."))
            .child(paper).child(dimensions).child(presets).child(margins)
            .child(div().text_sm().child("Document language"))
            .child(Input::new(&self.language).aria_label("Document language tag").disabled(blocked))
            .child(div().text_sm().child(if language.is_empty() || language == "und" {
                "Language is undetermined. Set a language such as en-US for accessibility."
            } else {
                "Language tags such as en-US or zh-Hans are used in printed documents."
            }))
            .child(div().text_sm().child("Header"))
            .child(Textarea::new(&self.header).aria_label("Page header").disabled(blocked))
            .child(div().text_sm().child("Footer"))
            .child(Textarea::new(&self.footer).aria_label("Page footer").disabled(blocked))
            .child(row().child(self.button(
                "work.document.page.numbers",
                if self.numbers { "Page numbers on" } else { "Page numbers off" },
                Command::ToggleNumbers, blocked, cx,
            ).selected(self.numbers)));
        body = match draft {
            Ok(page) => body.child(Self::preview(&page)),
            Err(message) => body.child(div().id("work.document.page.problem").role(Role::Status).child(message)),
        };
        body.child(row()
            .child(self.button("work.document.page.save", "Save page settings",
                Command::Save { preview: false }, blocked || !changed, cx))
            .child(self.button("work.document.page.proof", "Save and preview",
                Command::Save { preview: true }, blocked || !changed, cx))
            .child(self.button("work.document.page.reset", "Restore saved settings", Command::Reset, blocked, cx))
            .child(self.button("work.document.page.copy", "Copy settings", Command::Copy, busy, cx))
            .child(self.button("work.document.page.cancel", "Discard draft", Command::Discard, busy, cx)))
    }
}
