// User-authored requests only. These values are never evaluated or applied
// to a live document. The original browser-note schema also validates them
// when the draft is written.
const STYLE_FIELDS: [(&str, &str); 13] = [
    ("color", "Text color"), ("backgroundColor", "Background"), ("opacity", "Opacity"),
    ("fontFamily", "Font family"), ("fontSize", "Font size"), ("fontWeight", "Font weight"),
    ("lineHeight", "Line height"), ("letterSpacing", "Letter spacing"), ("padding", "Padding"),
    ("margin", "Margin"), ("borderRadius", "Corner radius"), ("width", "Width"), ("height", "Height"),
];
type Requests = std::collections::BTreeMap<&'static str, String>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tool { Draw, Move, Resize }
struct Markup {
    focus: FocusHandle,
    tool: Tool,
    expanded: bool,
    styles: Vec<(Entity<InputState>, Subscription)>,
    undo: std::collections::VecDeque<Vec<Row>>,
    redo: Vec<Vec<Row>>,
    revision: u64,
}
impl Markup {
    fn new(w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Self {
        let styles = STYLE_FIELDS.iter().map(|_| {
            let input = cx.new(|cx| InputState::new(w, cx).placeholder("No change")
                .validate(|text, _| text.encode_utf16().take(201).count() <= 200 && !text.contains('\0')));
            let keep = cx.subscribe_in(&input, w, |_, _, event, _, cx| {
                if matches!(event, InputEvent::Change) { cx.notify(); }
            });
            (input, keep)
        }).collect();
        Self { focus: cx.focus_handle(), tool: Tool::Draw, expanded: false, styles,
            undo: Default::default(), redo: Vec::new(), revision: 0 }
    }
    fn requests(&self, cx: &App) -> Result<Requests, &'static str> {
        let mut styles = Requests::new();
        for ((key, label), (input, _)) in STYLE_FIELDS.into_iter().zip(&self.styles) {
            let value = input.read(cx).value();
            let value = value.trim();
            if value.is_empty() { continue; }
            let compact: String = value.chars().filter(|c| !c.is_whitespace())
                .map(|c| c.to_ascii_lowercase()).collect();
            if value.encode_utf16().count() > 200
                || value.chars().any(|c| c.is_control() || "<>;{}".contains(c))
                || ["url(", "expression(", "javascript:", "@import"].iter().any(|bad| compact.contains(bad))
            {
                return Err(label);
            }
            styles.insert(key, value.to_owned());
        }
        Ok(styles)
    }
    fn set_requests(&mut self, styles: &Requests, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        for ((key, _), (input, _)) in STYLE_FIELDS.into_iter().zip(&self.styles) {
            let value = styles.get(key).cloned().unwrap_or_default();
            input.update(cx, |state, cx| state.set_value(value, w, cx));
        }
        self.expanded = !styles.is_empty();
    }
    fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.styles.iter().any(|(input, _)| input.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()))
    }
}

impl Area {
    fn adjust(&self, dx: f32, dy: f32, resize: bool) -> Self {
        if resize {
            let max_width = (1. - self.x).max(0.0001);
            let max_height = (1. - self.y).max(0.0001);
            Self {
                width: (self.width + dx).clamp(max_width.min(0.005), max_width),
                height: (self.height + dy).clamp(max_height.min(0.005), max_height),
                ..*self
            }
        } else {
            Self {
                x: (self.x + dx).clamp(0., (1. - self.width).max(0.)),
                y: (self.y + dy).clamp(0., (1. - self.height).max(0.)),
                ..*self
            }
        }
    }
}

#[derive(Clone, Copy)]
enum RowAction { Edit(usize), Delete(usize), Earlier(usize), Later(usize), Undo, Redo, Clear }

impl Editor {
    fn has_input(&self, cx: &App) -> bool {
        !self.input.read(cx).value().trim().is_empty()
            || self.markup.styles.iter().any(|(input, _)| !input.read(cx).value().trim().is_empty())
    }
    fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.input.update(cx, |input, cx| input.marked_text_range(w, cx).is_some())
            || self.markup.composing(w, cx)
    }
    fn checkpoint(&mut self) {
        // Bound history independently of image size. No screenshots, page URLs
        // or GPUI inputs are duplicated when saving a history entry.
        if self.markup.undo.len() >= 24 { self.markup.undo.pop_front(); }
        self.markup.undo.push_back(self.rows.clone());
        self.markup.redo.clear();
        self.markup.revision = self.markup.revision.wrapping_add(1);
    }
    fn reset_note(&mut self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        self.editing = None;
        self.element = None;
        self.selection = Area::FULL;
        self.anchor = None;
        self.markup.tool = Tool::Draw;
        self.input.update(cx, |input, cx| input.set_value("", w, cx));
        self.markup.set_requests(&Requests::new(), w, cx);
        self.markup.focus.focus(w, cx);
    }
    fn operate(&mut self, action: RowAction, revision: u64, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.markup.revision != revision || self.editing.is_some() || self.saving
            || self.anchor.is_some() || self.has_input(cx) || self.composing(w, cx) { return; }
        match action {
            RowAction::Edit(i) => {
                let Some(row) = self.rows.get(i) else { return; };
                self.editing = Some(i);
                self.selection = row.area;
                self.element = row.element;
                if let Some(list) = &mut self.elements { list.open = false; }
                self.markup.tool = Tool::Move;
                self.input.update(cx, |input, cx| input.set_value(row.note.clone(), w, cx));
                self.markup.set_requests(&row.styles, w, cx);
                self.input.read(cx).focus_handle(cx).focus(w, cx);
            }
            RowAction::Delete(i) if i < self.rows.len() => {
                self.checkpoint();
                self.rows.remove(i);
            }
            RowAction::Earlier(i) if i > 0 && i < self.rows.len() => {
                self.checkpoint();
                self.rows.swap(i - 1, i);
            }
            RowAction::Later(i) if i < self.rows.len().saturating_sub(1) => {
                self.checkpoint();
                self.rows.swap(i, i + 1);
            }
            RowAction::Clear if !self.rows.is_empty() => {
                self.checkpoint();
                self.rows.clear();
            }
            RowAction::Undo => {
                if let Some(prior) = self.markup.undo.pop_back() {
                    self.markup.redo.push(std::mem::replace(&mut self.rows, prior));
                    self.markup.revision = self.markup.revision.wrapping_add(1);
                }
            }
            RowAction::Redo => {
                if let Some(next) = self.markup.redo.pop() {
                    self.markup.undo.push_back(std::mem::replace(&mut self.rows, next));
                    self.markup.revision = self.markup.revision.wrapping_add(1);
                }
            }
            _ => {}
        }
    }
    fn key(&mut self, event: &KeyDownEvent, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let key = &event.keystroke;
        if key.modifiers.control && !key.modifiers.alt && !key.modifiers.platform
            && matches!(key.key.as_str(), "z" | "y") {
            let action = if key.key == "y" || key.modifiers.shift { RowAction::Redo } else { RowAction::Undo };
            self.operate(action, self.markup.revision, w, cx);
            cx.stop_propagation();
            return;
        }
        if key.modifiers.alt || key.modifiers.control || key.modifiers.platform { return; }
        if key.key == "escape" {
            if let Some((_, previous, element)) = self.anchor.take() {
                self.selection = previous;
                self.element = element;
            }
            else if !self.composing(w, cx) { self.reset_note(w, cx); }
            cx.stop_propagation();
            return;
        }
        if self.anchor.is_some() { return; }
        let Some(bounds) = self.bounds.get() else { return; };
        let step = if key.modifiers.shift { 48. } else { 12. };
        let (dx, dy) = match key.key.as_str() {
            "up" => (0., -step), "down" => (0., step),
            "left" => (-step, 0.), "right" => (step, 0.),
            "enter" => {
                self.input.read(cx).focus_handle(cx).focus(w, cx);
                cx.stop_propagation();
                return;
            }
            _ => return,
        };
        if self.markup.tool == Tool::Draw && self.selection.width == 1. && self.selection.height == 1. {
            self.set_area(Area::between((0.5, 0.5), (0.5, 0.5)));
        }
        self.set_area(self.selection.adjust(
            dx / f32::from(bounds.size.width).max(1.), dy / f32::from(bounds.size.height).max(1.),
            self.markup.tool == Tool::Resize,
        ));
        cx.stop_propagation();
    }
}

impl OrdinaryStartupView {
    fn browser_area_tools(&self, editor: &Editor, token: &Arc<AtomicBool>, cx: &mut Context<Self>) -> Div {
        let mut bar = div().flex().flex_wrap().items_center().gap_1().rounded(px(14.)).p_1().bg(cx.theme().muted);
        let locked = editor.saving || editor.anchor.is_some();
        for (id, label, tool) in [
            ("ordinary.browser.notes.draw", "Draw", Tool::Draw),
            ("ordinary.browser.notes.move", "Move", Tool::Move),
            ("ordinary.browser.notes.resize", "Resize", Tool::Resize),
        ] {
            let active = token.clone();
            bar = bar.child(Button::new(id).ghost().compact().rounded_full().label(label)
                .selected(editor.markup.tool == tool)
                .on_activate(locked, cx.listener(move |s, _, w, cx| {
                    s.edit_browser_note(&active, |e, cx| {
                        e.markup.tool = tool;
                        e.markup.focus.focus(w, cx);
                    }, cx);
                })));
        }
        let center = token.clone();
        bar.child(Button::new("ordinary.browser.notes.center").ghost().compact().rounded_full().label("Center")
            .accessibility_label("Mark center")
            .on_activate(locked, cx.listener(move |s, _, w, cx| {
                s.edit_browser_note(&center, |e, cx| {
                    e.element = None;
                    e.set_area(Area::between((0.5, 0.5), (0.5, 0.5)));
                    e.markup.tool = Tool::Move;
                    e.markup.focus.focus(w, cx);
                }, cx);
            })))
    }

    fn browser_style_requests(&self, editor: &Editor, token: &Arc<AtomicBool>, cx: &mut Context<Self>) -> Div {
        let selected = editor.markup.requests(cx);
        let count = selected.as_ref().map_or(0, |r| r.len());
        let label = if editor.markup.expanded { "Hide styles".to_owned() }
            else if count == 0 { "Request styles".to_owned() }
            else { format!("Styles · {count}") };
        let toggle = token.clone();
        let mut panel = div().flex().flex_col().gap_1()
            .child(Button::new("ordinary.browser.notes.styles").ghost().compact().rounded_full()
                .icon(ShellIcon::SlidersHorizontal).label(label)
                .on_activate(editor.saving, cx.listener(move |s, _, _, cx| {
                    s.edit_browser_note(&toggle, |e, _| e.markup.expanded = !e.markup.expanded, cx);
                })));
        if let Err(field) = selected {
            panel = panel.child(format!("{field} requires a plain value of up to 200 characters without links, code or declarations."));
        }
        if !editor.markup.expanded { return panel; }
        let mut fields = div().flex().flex_wrap().gap_2();
        for ((_, name), (input, _)) in STYLE_FIELDS.into_iter().zip(&editor.markup.styles) {
            fields = fields.child(div().flex().flex_col().gap_1().w(px(178.))
                .child(name)
                .child(Input::new(input).aria_label(format!("Requested {name}")).disabled(editor.saving)));
        }
        let clear = token.clone();
        panel.child("These requests describe changes for the draft. They do not change the page.")
            .child(fields)
            .child(Button::new("ordinary.browser.notes.styles.clear").label("Clear requested styles")
                .on_activate(editor.saving, cx.listener(move |s, _, w, cx| {
                    s.edit_browser_note(&clear, |e, cx| {
                        if !e.markup.composing(w, cx) { e.markup.set_requests(&Requests::new(), w, cx); }
                    }, cx);
                })))
    }

    fn browser_staged_notes(&self, editor: &Editor, token: &Arc<AtomicBool>, cx: &mut Context<Self>) -> Div {
        if editor.rows.is_empty() && editor.markup.undo.is_empty() && editor.markup.redo.is_empty() {
            return div();
        }
        let locked = editor.saving || editor.anchor.is_some() || editor.editing.is_some() || editor.has_input(cx);
        let revision = editor.markup.revision;
        let button = |id: &'static str, i: usize, name: &'static str, action: RowAction, disabled: bool| {
            let token = token.clone();
            Button::new((id, i)).ghost().compact().rounded_full().label(name).on_activate(locked || disabled, cx.listener(move |s, _, w, cx| {
                s.edit_browser_note(&token, |e, cx| e.operate(action, revision, w, cx), cx);
            }))
        };
        let mut panel = div().flex().flex_col().gap_2().flex_shrink_0()
            .child(div().flex().items_center().flex_wrap().gap_1()
                .child(div().flex_1().child(format!("Notes · {}", editor.rows.len())))
                .child(button("ordinary.browser.notes.undo", 0, "Undo", RowAction::Undo, editor.markup.undo.is_empty()))
                .child(button("ordinary.browser.notes.redo", 0, "Redo", RowAction::Redo, editor.markup.redo.is_empty()))
                .child(button("ordinary.browser.notes.clear", 0, "Clear all notes", RowAction::Clear, editor.rows.is_empty())));
        if locked && !editor.rows.is_empty() && !editor.saving {
            panel = panel.child("Finish your comment to edit the list.");
        }
        for (i, row) in editor.rows.iter().enumerate() {
            let mut item = div().flex().flex_col().gap_1().p_2().rounded(px(12.)).bg(cx.theme().muted)
                .child(div().flex().items_center().gap_2()
                    .child(div().size(px(24.)).flex_shrink_0().rounded_full().flex().items_center().justify_center()
                        .bg(cx.theme().primary).text_color(cx.theme().primary_foreground).child((i + 1).to_string()))
                    .child(div().flex_1().min_w_0().child(row.note.clone())))
                .child(div().text_xs().text_color(cx.theme().muted_foreground).child(row.area.describe()));
            if let Some(element) = row.element.and_then(|index| editor.bound(index, row.area)) {
                item = item.child(element.details(i + 1));
            }
            if !row.styles.is_empty() {
                let summary = STYLE_FIELDS.iter().filter_map(|(key, label)|
                    row.styles.get(key).map(|v| format!("{label} = {v}"))).collect::<Vec<_>>().join(" · ");
                item = item.child(summary);
            }
            panel = panel.child(item.child(div().flex().flex_wrap().gap_1()
                .child(button("ordinary.browser.notes.edit", i, "Edit note", RowAction::Edit(i), false))
                .child(button("ordinary.browser.notes.up", i, "Move up", RowAction::Earlier(i), i == 0))
                .child(button("ordinary.browser.notes.down", i, "Move down", RowAction::Later(i), i + 1 == editor.rows.len()))
                .child(button("ordinary.browser.notes.remove", i, "Remove note", RowAction::Delete(i), false))));
        }
        panel
    }
}
