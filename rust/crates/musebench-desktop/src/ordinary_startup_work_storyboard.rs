use super::*;
use editing::StoryField;
use musebench_core::work::creative_edit::controls::storyboard::{Change, Edit, Page, Transition};

#[derive(Default)]
pub(super) struct Form {
    scene: Option<String>,
    media_page: usize,
    confirmation: Option<(String, u64)>,
}
impl Form {
    pub(super) fn restore(&mut self, page: &Page, index: usize) {
        let next = page.scenes.iter().find(|scene| scene.index == index).map(|scene| scene.id.clone());
        if self.scene != next { self.media_page = 0; }
        self.scene = next;
        self.confirmation = None;
    }
}

#[derive(Clone)]
struct DragScene {
    item: String,
    revision: u64,
    page: usize,
    id: String,
    number: usize,
}
struct DragLabel(usize);
impl gpui_kit::Render for DragLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl gpui_kit::IntoElement {
        div().bg(rgb(0x365882)).text_color(rgb(0xffffff)).p_2().child(format!("Move scene {}", self.0))
    }
}
fn drop_scene(v: &mut OrdinaryStartupView, dragged: &DragScene, destination: usize, cx: &mut Context<OrdinaryStartupView>) {
    if v.work.busy || v.work.fenced || v.work.has_unsaved() || dragged.number == destination + 1 { return; }
    let Some((item, revision, doc)) = &v.work.selected else { return; };
    if dragged.item != *item || dragged.revision != *revision { return; }
    let Some(page) = doc.controls.storyboard.as_ref().filter(|s| s.page == dragged.page) else { return; };
    let change = Change::Scene { id: dragged.id.clone(), edit: Edit::Move(destination) };
    if !change.permitted(page) { return; }
    let Some(f) = form(v) else { return; };
    if f.confirmation.is_some() { return; }
    v.work.apply_direct(v.saved.inputs.work_package(), DirectEdit::Manage(Action::Storyboard(change)),
        "Storyboard reordered", cx);
}

fn form(view: &mut OrdinaryStartupView) -> Option<&mut Form> {
    view.work.objects.as_mut()?.storyboard.as_mut()
}

fn action(
    label: String,
    change: Change,
    page: &Page,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> impl IntoElement {
    Button::new(SharedString::from(format!("work.story.change.{label}")))
        .label(label)
        .on_activate(
            busy || !change.permitted(page),
            cx.listener(move |v, _, _, cx| {
                if let Some(form) = form(v) {
                    form.confirmation = None;
                }
                v.work.apply_direct(
                    v.saved.inputs.work_package(),
                    DirectEdit::Manage(Action::Storyboard(change.clone())),
                    "Storyboard updated",
                    cx,
                );
            }),
        )
}

pub(super) fn render(
    work: &WorkBrowse,
    state: &Form,
    page: &Page,
    busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut body = div().flex().flex_col().gap_2();
    let Some((item, revision, doc)) = &work.selected else {
        return body;
    };
    let binding = (item.clone(), *revision);
    let summary = format!(
        "{} scenes · {:.2} seconds · {} missing media",
        page.count,
        f64::from(page.duration_ticks) / f64::from(page.timebase),
        page.missing_media.len()
    );
    body = body.child(
        div()
            .id("work.story.summary")
            .role(Role::Group)
            .aria_label(summary.clone())
            .child(summary),
    );
    if state.confirmation.as_ref() == Some(&binding) {
        let prompt = format!(
            "Replace {} tracks, {} clips and {} captions with this storyboard? {} scenes will use missing-media cards.",
            page.replaced_tracks,
            page.replaced_clips,
            page.replaced_captions,
            page.missing_media.len()
        );
        return body.child(
            div()
                .id("work.story.confirm")
                .role(Role::Dialog)
                .aria_label("Replace timeline from storyboard")
                .child(prompt)
                .child(action(
                    "Replace timeline and captions".into(),
                    Change::BuildTimeline { confirmed: true },
                    page,
                    busy,
                    cx,
                ))
                .child(
                    Button::new("work.story.cancel")
                        .label("Cancel replacement")
                        .on_activate(
                            busy,
                            cx.listener(|v, _, _, cx| {
                                if let Some(f) = form(v) {
                                    f.confirmation = None;
                                }
                                cx.notify();
                            }),
                        ),
                ),
        );
    }
    let mut toolbar = div()
        .flex()
        .flex_wrap()
        .gap_2()
        .child(action(
            "Add storyboard scene".into(),
            Change::Add,
            page,
            busy,
            cx,
        ))
        .child(
            Button::new("work.story.build")
                .label("Build editable timeline")
                .on_activate(
                    busy || page.count == 0,
                    cx.listener(move |v, _, _, cx| {
                        if let Some(f) = form(v) {
                            f.confirmation = Some(binding.clone());
                        }
                        cx.notify();
                    }),
                ),
        );
    for (index, (name, next, enabled)) in [
        (
            "Previous storyboard scenes",
            page.page.saturating_sub(1),
            page.page > 0,
        ),
        ("Next storyboard scenes", page.page + 1, page.more),
    ]
    .into_iter()
    .enumerate()
    {
        if !enabled {
            continue;
        }
        let item = item.clone();
        let revision = *revision;
        let text_page = doc.text_page;
        toolbar = toolbar.child(
            Button::new(("work.story.page", index))
                .label(name)
                .on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        if let Some(f) = form(v) {
                            f.scene = None;
                            f.confirmation = None;
                            f.media_page = 0;
                        }
                        v.work.request(
                            Request::Document {
                                item: item.clone(),
                                revision,
                                text_page,
                                paragraph_page: next,
                            },
                            cx,
                        );
                    }),
                ),
        );
    }
    body = body.child(toolbar);
    if page.count > 1 {
        body = body.child("Drag a scene to another numbered slot, or use the move buttons on the selected scene.");
    }
    if page.page > 0 && !busy {
        let destination = page.page * musebench_core::work::creative_edit::controls::storyboard::PAGE_SIZE - 1;
        body = body.child(div().id("work.story.drop.before").p_2().child("Drop at end of previous page")
            .on_drop(cx.listener(move |v, drag: &DragScene, _, cx| drop_scene(v, drag, destination, cx))));
    }
    for scene in &page.scenes {
        let id = scene.id.clone();
        let drag = DragScene { item: item.clone(), revision: *revision, page: page.page,
            id: id.clone(), number: scene.index + 1 };
        let destination = scene.index;
        let mut slot = div().id(SharedString::from(format!("work.story.slot.{id}")))
            .flex().flex_wrap().gap_2().items_center().child(
            Button::new(SharedString::from(format!("work.story.pick.{id}")))
                .label(format!("Scene {} · {}", scene.index + 1, scene.title))
                .on_activate(
                    busy,
                    cx.listener(move |v, _, _, cx| {
                        if let Some(f) = form(v) {
                            f.scene = Some(id.clone());
                            f.media_page = 0;
                        }
                        cx.notify();
                    }),
                ),
        ).child(format!("{:.2}–{:.2} s · {}{}",
            f64::from(scene.start) / f64::from(page.timebase),
            f64::from(scene.start + scene.duration) / f64::from(page.timebase),
            if scene.transition == Transition::Cut { "Cut" } else { "Crossfade" },
            if scene.missing_media { " · Missing media" } else { "" }));
        if !busy && page.count > 1 {
            slot = slot.on_drag(drag, |d, _, _, cx| cx.new(|_| DragLabel(d.number)))
                .on_drop(cx.listener(move |v, drag: &DragScene, _, cx| drop_scene(v, drag, destination, cx)));
        }
        body = body.child(slot);
    }
    if page.more && !busy {
        let destination = (page.page + 1) * musebench_core::work::creative_edit::controls::storyboard::PAGE_SIZE;
        body = body.child(div().id("work.story.drop.after").p_2().child("Drop at start of next page")
            .on_drop(cx.listener(move |v, drag: &DragScene, _, cx| drop_scene(v, drag, destination, cx))));
    }
    let Some(scene) = page
        .scenes
        .iter()
        .find(|s| Some(&s.id) == state.scene.as_ref())
    else {
        return body;
    };
    let selected_media = scene
        .asset_id
        .as_ref()
        .and_then(|id| page.assets.iter().find(|a| a.reference.id == *id))
        .map(|a| a.name.as_str())
        .unwrap_or("Missing media placeholder");
    let detail = format!(
        "{} · {:.2} seconds · {} · {}",
        scene.title,
        f64::from(scene.duration) / f64::from(page.timebase),
        if scene.transition == Transition::Cut {
            "Cut"
        } else {
            "Crossfade"
        },
        selected_media
    );
    body = body.child(
        div()
            .id("work.story.details")
            .role(Role::Group)
            .aria_label(detail.clone())
            .child(detail),
    );
    let mut edits = div().flex().flex_wrap().gap_2();
    if scene.overlap > 0 {
        body = body.child(format!("Overlaps the previous scene by {:.3} s.", f64::from(scene.overlap) / f64::from(page.timebase)));
    }
    for (id, label, value) in [
        ("work.story.script", "Narration", scene.narration.as_str()),
        ("work.story.caption", "Caption", scene.caption.as_deref().unwrap_or("")),
    ] {
        if !value.is_empty() {
            let mut text = value.chars().take(480).collect::<String>();
            if text.len() < value.len() { text.push('…'); }
            let summary = format!("{label} · {text}");
            body = body.child(div().id(id).role(Role::Label).aria_value(summary.clone()).child(summary));
        }
    }
    for (i, field) in [
        StoryField::Title,
        StoryField::Duration,
        StoryField::Narration,
        StoryField::Caption,
    ]
    .into_iter()
    .enumerate()
    {
        let id = scene.id.clone();
        edits = edits.child(
            Button::new(("work.story.field", i))
                .label(format!("Edit {}", field.label()))
                .on_activate(
                    busy,
                    cx.listener(move |v, _, w, cx| v.work.edit_story_field(&id, field, w, cx)),
                ),
        );
    }
    let change = |edit| Change::Scene {
        id: scene.id.clone(),
        edit,
    };
    if scene.index > 0 {
        edits = edits.child(action("Move scene to start".into(), change(Edit::Move(0)), page, busy, cx));
    }
    if scene.index + 1 < page.count {
        edits = edits.child(action("Move scene to end".into(), change(Edit::Move(page.count - 1)), page, busy, cx));
    }
    for (name, edit) in [
        (
            "Move scene earlier",
            Edit::Move(scene.index.saturating_sub(1)),
        ),
        ("Move scene later", Edit::Move(scene.index + 1)),
        ("Cut transition", Edit::Transition(Transition::Cut)),
        (
            "Crossfade transition",
            Edit::Transition(Transition::Crossfade),
        ),
        ("Clear scene media", Edit::Media(None)),
        ("Remove scene", Edit::Remove),
    ] {
        let same = matches!(edit, Edit::Move(to) if to == scene.index);
        edits = edits.child(action(name.into(), change(edit), page, busy || same, cx));
    }
    body = body.child(edits);
    let mut assets = div().flex().flex_wrap().gap_2();
    let last = page.asset_page_count().saturating_sub(1);
    let current = state.media_page.min(last);
    for a in page.asset_page(current) {
        let change = change(Edit::Media(Some(a.reference.clone())));
        let label = format!("Use media · {}", a.name);
        assets = assets.child(
            Button::new(SharedString::from(format!(
                "work.story.media.{}",
                a.reference.id
            )))
            .label(label)
            .on_activate(
                busy || !change.permitted(page),
                cx.listener(move |v, _, _, cx| {
                    v.work.apply_direct(
                        v.saved.inputs.work_package(),
                        DirectEdit::Manage(Action::Storyboard(change.clone())),
                        "Storyboard media updated",
                        cx,
                    );
                }),
            ),
        );
    }
    for (i, (label, n, enabled)) in [
        (
            "Previous storyboard media",
            current.saturating_sub(1),
            current > 0,
        ),
        ("Next storyboard media", current + 1, current < last),
    ]
    .into_iter()
    .enumerate()
    {
        if enabled {
            assets = assets.child(
                Button::new(("work.story.media.page", i))
                    .label(label)
                    .on_activate(
                        busy,
                        cx.listener(move |v, _, _, cx| {
                            if let Some(f) = form(v) {
                                f.media_page = n;
                            }
                            cx.notify();
                        }),
                    ),
            );
        }
    }
    body.child(assets)
}
