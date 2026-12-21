// The visible controller, document and user selection must all survive
// capture. A later scan cannot be combined with an earlier editor's pixels.
#[derive(Clone)]
struct NoteCapture {
    owner: Selection,
    status: Rc<RefCell<security::Status>>,
    epoch: u64,
    url: String,
    web: Entity<gpui_webview::WebView>,
    rect: [i32; 4],
    ticket: Arc<AtomicBool>,
    expires: Instant,
}

impl NoteCapture {
    fn valid(&self, view: &OrdinaryStartupView, w: &Window, cx: &App) -> bool {
        let b = &view.session_browser;
        Instant::now() < self.expires && w.is_visible() && w.is_window_active()
            && b.notes.capturing() && b.notes.current(&self.ticket)
            && b.web.as_ref() == Some(&self.web)
            && view.browser_note_current(&self.owner, &self.status, self.epoch, &self.url, cx)
            && geometry(self.web.read(cx)) == Some(self.rect)
            && self.status.borrow().notes_live.as_ref().and_then(|weak| weak.upgrade())
                .is_some_and(|live| Arc::ptr_eq(&live, &self.ticket))
    }

    async fn identify(
        &self, raw: ICoreWebView2, before: &[u8], view: WeakEntity<OrdinaryStartupView>,
        cx: &AsyncWindowContext,
    ) -> Option<ElementList> {
        let guard = self.clone();
        let context = RefCell::new(cx.clone());
        let current = Rc::new(move || {
            if !guard.ticket.load(Ordering::Acquire) || Instant::now() >= guard.expires { return false; }
            let Ok(mut context) = context.try_borrow_mut() else { return false };
            context.update(|w, cx| {
                let Some(handle) = view.upgrade() else { return false };
                guard.valid(handle.read(cx), w, cx)
            }).unwrap_or(false)
        });
        if !current() { return None; }
        let checked = current.clone();
        let executor = cx.background_executor().clone();
        let rows = super::review::note_targets(
            raw.clone(), executor.clone(), None, move || checked(),
        ).await.ok()?;
        if !current() || rows.len() > 40 { return None; }
        let items = rows.into_iter().map(NoteElement::from_target).collect::<Option<Vec<_>>>()?;

        // An unchanged URL and controller rectangle cannot prove a stationary
        // page. Require identical bounded WebView captures on both sides of
        // inspection, including any scrolling, animation or overlay changes.
        let deadline = self.expires.min(Instant::now() + Duration::from_secs(5));
        let (tx, rx) = async_channel::bounded(1);
        crate::retained_site_preview::pixels::capture(&raw, deadline, move |bytes| {
            let _ = tx.try_send(bytes);
        })?;
        loop {
            if !current() || Instant::now() >= deadline { return None; }
            match rx.try_recv() {
                Ok(Some(after)) if after.as_slice() == before => break,
                Err(async_channel::TryRecvError::Empty) => executor.timer(Duration::from_millis(8)).await,
                _ => return None,
            }
        }
        current().then_some(ElementList { items, open: true })
    }
}

// Indices in staged rows and undo history point only into this editor's
// immutable list. No page-side identity or action capability is saved.
struct ElementList {
    items: Vec<NoteElement>,
    open: bool,
}

struct NoteElement {
    area: Area,
    value: Value,
}

impl NoteElement {
    fn from_target(value: Value) -> Option<Self> {
        let selector = value["selector"].as_str()?;
        let tag = value["tag"].as_str()?;
        let text = value["text"].as_str()?;
        if value.as_object()?.len() != 5 || value["title"] != ""
            || !selector.starts_with("html > body:nth-of-type(") || selector.len() > 1024
            || tag.is_empty() || tag.len() > 32 || text.encode_utf16().count() > 600
            || [selector, tag, text].iter().any(|s| s.chars().any(char::is_control))
        {
            return None;
        }
        let rect = &value["rect"];
        if rect.as_object()?.len() != 4 { return None; }
        let unit = |k: &str| rect[k].as_f64().filter(|n| (0.0..=1.0).contains(n));
        let (x, y, width, height) = (unit("x")?, unit("y")?, unit("width")?, unit("height")?);
        if width <= 0. || height <= 0. || x + width > 1.001 || y + height > 1.001 { return None; }
        let area = Area { x: x as f32, y: y as f32, width: width as f32, height: height as f32 };
        Some(Self { area, value })
    }

    fn name(&self) -> String {
        let tag = self.value["tag"].as_str().unwrap_or_default();
        let text = self.value["text"].as_str().unwrap_or_default();
        if text.is_empty() { format!("<{tag}>") } else { format!("<{tag}> · {text}") }
    }

    fn details(&self, index: usize) -> Div {
        let selector = self.value["selector"].as_str().unwrap_or_default().to_owned();
        div().flex().flex_col().min_w_0().gap_1()
            .child(div().id(("ordinary.browser.notes.element.text", index))
                .overflow_x_scroll().whitespace_nowrap().child(self.name()))
            .child(div().id(("ordinary.browser.notes.element.selector", index))
                .overflow_x_scroll().whitespace_nowrap().child(selector))
    }
}

impl Editor {
    fn bound(&self, index: usize, area: Area) -> Option<&NoteElement> {
        self.elements.as_ref()?.items.get(index).filter(|item| item.area == area)
    }

    fn set_area(&mut self, area: Area) {
        if self.selection != area { self.element = None; }
        self.selection = area;
    }

    fn clear_elements(&mut self) {
        self.elements = None;
        self.element = None;
        for row in &mut self.rows { row.element = None; }
        for rows in self.markup.undo.iter_mut().chain(self.markup.redo.iter_mut()) {
            for row in rows { row.element = None; }
        }
        self.markup.revision = self.markup.revision.wrapping_add(1);
    }

    fn choose_element(&mut self, index: usize, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        if self.anchor.is_some() || self.composing(w, cx) { return; }
        let Some(elements) = self.elements.as_mut().filter(|list| list.open) else { return };
        let Some(target) = elements.items.get(index) else { return };
        self.selection = target.area;
        self.element = Some(index);
        elements.open = false;
        self.markup.tool = Tool::Move;
        self.input.read(cx).focus_handle(cx).focus(w, cx);
    }
}

impl OrdinaryStartupView {
    fn browser_note_elements(&self, editor: &Editor, token: &Arc<AtomicBool>, cx: &mut Context<Self>) -> Div {
        let mut panel = div().flex().flex_col().gap_1().min_w_0();
        let Some(elements) = &editor.elements else { return panel };
        let count = elements.items.len();
        if count == 0 {
            return panel.child("No eligible elements were found. You can still draw an area on this screenshot.");
        }
        let locked = editor.saving || editor.anchor.is_some();
        let toggle = token.clone();
        let label = if elements.open { "Hide element list".to_owned() } else { format!("Choose an element ({count})") };
        let mut buttons = div().flex().flex_wrap().gap_1()
            .child(Button::new("ordinary.browser.notes.element.list").label(label)
                .on_activate(locked, cx.listener(move |s, _, _, cx| {
                    s.edit_browser_note(&toggle, |editor, _| {
                        if editor.anchor.is_none() {
                            if let Some(list) = &mut editor.elements { list.open = !list.open; }
                        }
                    }, cx);
                })));
        if let Some(element) = editor.element.and_then(|i| editor.bound(i, editor.selection)) {
            let detach = token.clone();
            buttons = buttons.child(Button::new("ordinary.browser.notes.element.detach").label("Use area only")
                .on_activate(locked, cx.listener(move |s, _, _, cx| {
                    s.edit_browser_note(&detach, |editor, _| {
                        if editor.anchor.is_none() { editor.element = None; }
                    }, cx);
                })));
            panel = panel.child("Selected element · Moving or resizing the area removes its page reference.")
                .child(element.details(0));
        } else {
            panel = panel.child("Area only · Choose an element to include its selector and visible text.");
        }
        panel = panel.child(buttons);
        if !elements.open { return panel; }
        let mut choices = div().id("ordinary.browser.notes.element.choices")
            .role(Role::Group).aria_label("Elements in this screenshot")
            .h(px(162.)).flex_shrink_0().overflow_y_scroll();
        for (index, element) in elements.items.iter().enumerate() {
            let select = token.clone();
            let name = element.name();
            let mut summary: String = name.chars().take(88).collect();
            if summary.len() < name.len() { summary.push('…'); }
            choices = choices.child(div().flex().items_center().gap_2().py_1()
                .child(Button::new(("ordinary.browser.notes.element.select", index))
                    .label(format!("Select {}", index + 1))
                    .on_activate(locked, cx.listener(move |s, _, w, cx| {
                        s.edit_browser_note(&select, |e, cx| e.choose_element(index, w, cx), cx);
                    })))
                .child(div().flex().flex_col().min_w_0()
                    .child(summary).child(element.area.describe())));
        }
        panel.child(format!("{count} local results · Page text is untrusted."))
            .child(choices)
    }
}
