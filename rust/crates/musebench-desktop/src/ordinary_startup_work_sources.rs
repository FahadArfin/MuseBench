use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
use musebench_platform::ordinary_profile::{
    LegacyInputPreview, LegacyPromptReview, LegacySourceWorkspace,
};

enum Preview {
    Text(String, bool),
    Image(Arc<Image>, u32, u32),
}

impl From<LegacyInputPreview> for Preview {
    fn from(value: LegacyInputPreview) -> Self {
        match value {
            LegacyInputPreview::Text { excerpt, truncated } => Self::Text(excerpt, truncated),
            LegacyInputPreview::Thumbnail { png, width, height } => Self::Image(
                Arc::new(Image::from_bytes(ImageFormat::Png, png)),
                width,
                height,
            ),
        }
    }
}

pub(super) struct Panel {
    pub(super) workspace: LegacySourceWorkspace,
    input: Option<Entity<TextareaState>>,
    reviewed: Option<Arc<LegacyPromptReview>>,
    preview: Option<(usize, Preview)>,
    reader: Option<(std::rc::Rc<()>, crate::ordinary_message_text::SourceReader)>,
    subscription: Option<Subscription>,
    pub(super) dirty: bool,
}
impl Panel {
    pub(super) fn new(workspace: LegacySourceWorkspace) -> Self {
        Self {
            workspace,
            input: None,
            reviewed: None,
            preview: None,
            reader: None,
            subscription: None,
            dirty: false,
        }
    }
    pub(super) fn accept_attachment(&mut self, workspace: LegacySourceWorkspace) {
        self.workspace = workspace;
        self.reviewed = None;
        self.preview = None;
        self.reader = None;
    }
    pub(super) fn review(&self, cx: &App) -> Option<LegacyPromptReview> {
        self.current_review(cx).cloned()
    }
    fn current_review(&self, cx: &App) -> Option<&LegacyPromptReview> {
        let draft = self.input.as_ref()?.read(cx).value();
        self.reviewed.as_deref().filter(|r| {
            r.text() == draft.trim_matches(musebench_core::work::document::js_whitespace)
        })
    }
    pub(super) fn composing(&self, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> bool {
        self.input
            .as_ref()
            .is_some_and(|i| i.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()))
    }
    pub(super) fn render(
        &mut self,
        busy: bool,
        w: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let input = self
            .input
            .get_or_insert_with(|| {
                cx.new(|cx| {
                    TextareaState::new(w, cx)
                        .auto_grow(2, 8)
                        .placeholder("Ask Muse about this Work item")
                })
            })
            .clone();
        if self.subscription.is_none() {
            self.subscription = Some(cx.subscribe_in(&input, w, |view, field, event, _, cx| {
                if matches!(event, InputEvent::Change) {
                    if let Some(panel) = &mut view.work.sources {
                        panel.dirty = !field.read(cx).value().is_empty();
                        panel.reviewed = None;
                        panel.preview = None;
                        panel.reader = None;
                    }
                    cx.notify();
                }
            }));
        }
        let draft = input.read(cx).value();
        let has_text = !draft.is_empty();
        let has_request = !draft
            .trim_matches(musebench_core::work::document::js_whitespace)
            .is_empty();
        let mut panel = div().flex().flex_col().gap_2().child(
            div()
                .id("work.sources.heading")
                .role(Role::Heading)
                .aria_label(self.workspace.title.clone())
                .child(self.workspace.title.clone()),
        );
        panel = panel.child(
            Button::new("work.sources.back")
                .label(if has_text {
                    "Discard request and return to library"
                } else {
                    "Back to library"
                })
                .on_activate(
                    busy,
                    cx.listener(|v, _, w, cx| {
                        if v.work
                            .sources
                            .as_ref()
                            .and_then(|s| s.input.as_ref())
                            .is_some_and(|i| {
                                i.update(cx, |i, cx| i.marked_text_range(w, cx).is_some())
                            })
                        {
                            return;
                        }
                        v.work.sources = None;
                        v.work.request(Request::Library(None), cx);
                    }),
                ),
        );
        if self.workspace.includes_images() {
            panel = panel.child("This request lists local image files. If you send it, Muse may read the originals and their metadata. Image support depends on your CLI and model.");
        }
        for (i, row) in self.workspace.sources.iter().enumerate() {
            let label = format!("{} · {} bytes", row.name, row.bytes);
            panel = panel.child(
                div()
                    .id(SharedString::from(format!("work.sources.row.{i}")))
                    .role(Role::Group)
                    .aria_label(label.clone())
                    .child(label),
            );
            if let Some(review) = self
                .reviewed
                .as_ref()
                .filter(|_| self.current_review(cx).is_some())
            {
                let expected = Arc::downgrade(review);
                let visible = self.preview.as_ref().is_some_and(|(index, _)| *index == i);
                panel = panel.child(
                    Button::new(SharedString::from(format!("work.sources.preview.{i}")))
                        .label(if visible {
                            "Hide local preview"
                        } else {
                            "Preview reviewed file"
                        })
                        .on_activate(
                            busy,
                            cx.listener(move |v, _, w, cx| {
                                if let Some(review) = expected.upgrade() {
                                    v.preview_work_input(i, review, visible, w, cx);
                                }
                            }),
                        ),
                );
                if let Some((_, preview)) = self.preview.as_ref().filter(|(index, _)| *index == i) {
                    panel = match preview {
                        Preview::Text(text, truncated) => panel
                            .child(if *truncated {
                                "Local excerpt · more text follows"
                            } else {
                                "Local text preview"
                            })
                            .child(div().w_full().overflow_hidden().child(text.clone())),
                        Preview::Image(image, width, height) => panel
                            .child(format!("Local thumbnail · original {width} × {height}"))
                            .child(
                                img(image.clone())
                                    .w_full()
                                    .h(px(220.))
                                    .object_fit(ObjectFit::Contain),
                            ),
                    };
                }
            }
        }
        panel = panel
            .child(
                Button::new("work.sources.add")
                    .label("Attach text or image source")
                    .on_activate(
                        busy || self.workspace.sources.len() >= 8,
                        cx.listener(|v, _, w, cx| v.pick_work_source(w, cx)),
                    ),
            )
            .child(
                Textarea::new(&input)
                    .aria_label("Work request")
                    .disabled(busy),
            )
            .child(
                Button::new("work.sources.review")
                    .label("Review Work request")
                    .on_activate(
                        busy || !has_request,
                        cx.listener(|v, _, w, cx| v.review_source_prompt(w, cx)),
                    ),
            );
        if self.reader.is_none() {
            if let Some(review) = self.current_review(cx) {
                let text = review.prompt();
                let field = cx.new(|cx| {
                    let mut state = TextareaState::new(w, cx).auto_grow(4, 10);
                    state.set_value(text.to_owned(), w, cx);
                    state.set_readonly(true, cx);
                    state
                });
                let id = field.entity_id();
                let scope = std::rc::Rc::new(());
                let alive = std::rc::Rc::downgrade(&scope);
                let reader = crate::ordinary_message_text::SourceReader::new(
                    field,
                    text,
                    move |entity, _| entity == id && alive.upgrade().is_some(),
                );
                self.reader = Some((scope, reader));
            }
        }
        if self.current_review(cx).is_some() {
            if let Some((_, reader)) = &self.reader {
                panel = panel.child(reader.render("Prepared Work request".into()));
            }
        }
        panel
    }
}
impl OrdinaryStartupView {
    pub(super) fn reviewed_legacy_work_prompt(&self, cx: &App) -> Option<LegacyPromptReview> {
        self.work.sources.as_ref()?.review(cx)
    }
    fn preview_work_input(
        &mut self,
        index: usize,
        review: Arc<LegacyPromptReview>,
        hide: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.work.busy || self.work.fenced || !w.is_window_active() || !w.is_visible() {
            return;
        }
        let Some(panel) = self.work.sources.as_mut() else {
            return;
        };
        if !panel
            .reviewed
            .as_ref()
            .is_some_and(|r| Arc::ptr_eq(r, &review))
            || panel.current_review(cx).is_none()
            || panel.composing(w, cx)
            || hide != panel.preview.as_ref().is_some_and(|(i, _)| *i == index)
        {
            return;
        }
        panel.preview = None;
        cx.notify();
        if hide {
            return;
        }
        let owner = self.work.owner.clone();
        let generation = self.work.generation;
        self.work.busy = true;
        self.work.notice = None;
        let expected = Arc::downgrade(&review);
        let job = cx.background_executor().spawn(async move {
            let guard = owner.try_lock().ok()?;
            guard.as_ref()?.preview_reviewed_input(&review, index).ok()
        });
        cx.spawn_in(w, async move |this, cx| {
            let result = job.await;
            let _ = this.update_in(cx, |v, w, cx| {
                if generation != v.work.generation { return; }
                v.work.busy = false;
                cx.notify();
                let Some(panel) = v.work.sources.as_mut() else { return; };
                let Some(review) = expected.upgrade() else { return; };
                if !panel.reviewed.as_ref().is_some_and(|r| Arc::ptr_eq(r, &review))
                    || panel.current_review(cx).is_none() || v.work.fenced
                {
                    return;
                }
                match result {
                    Some(value) if w.is_visible() && w.is_window_active() => {
                        panel.preview = Some((index, value.into()));
                    }
                    Some(_) => {}
                    None => {
                        panel.reviewed = None;
                        panel.reader = None;
                        v.work.notice = Some("The file could not be verified. Review the request again before sending.".into());
                    }
                }
            });
        }).detach();
    }

    fn review_source_prompt(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.work.busy || self.work.fenced {
            return;
        }
        let Some(panel) = &mut self.work.sources else {
            return;
        };
        let Some(input) = &panel.input else {
            return;
        };
        if input.update(cx, |i, cx| i.marked_text_range(w, cx).is_some()) {
            return;
        }
        let text = input.read(cx).value().to_string();
        let field = input.entity_id();
        let workspace = panel.workspace.clone();
        let owner = self.work.owner.clone();
        let generation = self.work.generation;
        self.work.busy = true;
        self.work.notice = None;
        panel.reviewed = None;
        panel.preview = None;
        panel.reader = None;
        let job = cx.background_executor().spawn(async move {
            let guard = owner.try_lock().ok()?;
            guard
                .as_ref()?
                .prepare_legacy_prompt(&workspace, &text)
                .ok()
        });
        cx.spawn(async move|this,cx|{
            let result=job.await;
            let _=this.update(cx,|v,cx|{
                if generation!=v.work.generation{return;}
                v.work.busy=false;
                if let Some(panel)=&mut v.work.sources{
                    if !panel.input.as_ref().is_some_and(|i| i.entity_id() == field) { return; }
                    panel.reviewed = result.filter(|r| {
                        r.workspace() == &panel.workspace && panel.input.as_ref().is_some_and(|i| {
                            i.read(cx).value().trim_matches(musebench_core::work::document::js_whitespace) == r.text()
                        })
                    }).map(Arc::new);
                    if panel.reviewed.is_none(){v.work.notice=Some("Check that the request fits the message limit and that each source file is still readable. Reopen this Work item if it changed.".into());}
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}
