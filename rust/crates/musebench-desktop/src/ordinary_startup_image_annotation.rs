use super::*;
use gpui_kit::component::ActiveTheme;
use musebench_platform::ordinary_profile::OrdinaryProfile;

#[derive(Clone)]
struct AnnotationBinding {
    profile: Arc<OrdinaryProfile>,
    owner: Option<Selection>,
    revision: Rc<()>,
    index: usize,
    id: String,
    instance: u64,
}

impl AnnotationBinding {
    fn current(&self, view: &OrdinaryStartupView) -> bool {
        view.section == Section::Code && !view.closing && !view.opening
            && !view.busy() && !view.composer.close_review && view.composer.state == State::Ready
            && view.composer.media.failed_annotation.is_none()
            && !crate::ordinary_startup_view::native_composition()
            && self.owner.is_some() && view.selected == self.owner
            && view.saved.sidebar.active == self.owner && view.composer.bound == self.owner
            && Arc::ptr_eq(&self.profile, &view.saved.profile)
            && Rc::ptr_eq(&self.revision, &view.composer.media.revision)
            && view.composer.media.preview.as_ref().is_some_and(|p| p.index == self.index
                && p.id == self.id && p.edit.as_ref().is_some_and(|e| e.instance == self.instance))
    }
}

pub(super) fn same_mark(left: &Mark, right: &Mark) -> bool {
    match (left, right) {
        (Mark::V0(a), Mark::V0(b)) => a.kind == b.kind && a.x == b.x && a.y == b.y && a.text == b.text,
        (Mark::V1(a), Mark::V1(b)) => a.kind == b.kind && a.color == b.color && a.points.len() == b.points.len()
            && a.points.iter().zip(&b.points).all(|(x, y)| x.x == y.x && x.y == y.y),
        _ => false,
    }
}

fn paint_keyboard_cursor(window: &mut Window, bounds: Bounds<Pixels>, cursor: &Point) {
    use gpui_kit::PathBuilder;
    let x = bounds.left() + bounds.size.width * cursor.x as f32;
    let y = bounds.top() + bounds.size.height * cursor.y as f32;
    let left = (x - px(6.)).max(bounds.left());
    let right = (x + px(6.)).min(bounds.right());
    let top = (y - px(6.)).max(bounds.top());
    let bottom = (y + px(6.)).min(bounds.bottom());
    for (width, color) in [(3., 0x111827), (1., 0xffffff)] {
        for (a, b) in [(point(left, y), point(right, y)), (point(x, top), point(x, bottom))] {
            let mut path = PathBuilder::stroke(px(width));
            path.move_to(a);
            path.line_to(b);
            if let Ok(path) = path.build() { window.paint_path(path, rgb(color)); }
        }
    }
}

impl OrdinaryStartupView {
    fn edit_saved_marks(&mut self, binding: &AnnotationBinding, action: impl FnOnce(&mut Editor), cx: &mut Context<Self>) {
        if !binding.current(self) { return; }
        if let Some(edit) = self
            .composer
            .media
            .preview
            .as_mut()
            .and_then(|p| p.edit.as_mut())
        {
            action(edit);
            cx.notify();
        }
    }

    pub(super) fn saved_annotation_editor(
        &self,
        mut panel: Div,
        preview: &Preview,
        edit: &Editor,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> Div {
        let binding = AnnotationBinding {
            profile: self.saved.profile.clone(), owner: self.selected.clone(), revision: self.composer.media.revision.clone(),
            index: preview.index, id: preview.id.clone(), instance: edit.instance,
        };
        let size = preview.image.size(0);
        let iw = size.width.0.max(1) as f32;
        let ih = size.height.0.max(1) as f32;
        let scale = (360.0 / iw).min(210.0 / ih).min(1.0);
        let measured = Rc::new(RefCell::new(None::<ImageBounds>));
        let painted = measured.clone();
        let down = measured.clone();
        let keyboard_bounds = measured.clone();
        let keyboard_cursor = edit.keyboard_cursor.clone();
        let marks = edit.marks.clone();
        let pending = edit.pending.clone();
        let selected = edit.selected;
        let overlay = canvas(
            move |b, _, _| {
                *painted.borrow_mut() = Some(ImageBounds {
                    x: f32::from(b.origin.x),
                    y: f32::from(b.origin.y),
                    width: f32::from(b.size.width),
                    height: f32::from(b.size.height),
                });
            },
            move |bounds, _, w, _| {
                editor::paint_marks(w, bounds.clone(), &marks, pending.as_ref(), selected);
                paint_keyboard_cursor(w, bounds, &keyboard_cursor);
            },
        )
        .absolute()
        .size_full();
        let down_binding = binding.clone();
        let move_binding = binding.clone();
        let up_binding = binding.clone();
        let out_binding = binding.clone();
        let key_binding = binding.clone();
        let canvas = div()
            .id(SharedString::from(format!("ordinary.saved.image.canvas.keyboard.{}", edit.instance)))
            .role(Role::Group)
            .aria_label(format!("Annotate {}. Arrows move the cursor, Shift moves farther. Space or Enter places a mark, Escape cancels drawing. Position {:.0}% across, {:.0}% down.",
                preview.name, edit.keyboard_cursor.x * 100., edit.keyboard_cursor.y * 100.))
            .focusable().tab_stop(!disabled)
            .focus_visible(|style| style.border_1().border_color(cx.theme().ring))
            .relative().size_full()
            .child(img(preview.image.clone()).size_full())
            .child(overlay)
            .on_key_down(cx.listener(move |s, event: &KeyDownEvent, w, cx| {
                let key = &event.keystroke;
                if disabled || !key_binding.current(s) || !w.is_visible() || !w.is_window_active()
                    || key.modifiers.control || key.modifiers.alt || key.modifiers.platform || event.prefer_character_input
                    || crate::ordinary_startup_view::native_composition() { return; }
                let step = if key.modifiers.shift { 0.05 } else { 0.01 };
                let movement = match key.key.as_str() {
                    "left" => Some((-step, 0.)), "right" => Some((step, 0.)),
                    "up" => Some((0., -step)), "down" => Some((0., step)),
                    _ => None,
                };
                if let Some((dx, dy)) = movement {
                    s.edit_saved_marks(&key_binding, |e| {
                        if e.pending.is_none() || e.keyboard_drawing { e.move_keyboard_cursor(dx, dy); }
                    }, cx);
                } else if key.key == "escape" {
                    if !s.composer.media.preview.as_ref().and_then(|p| p.edit.as_ref()).is_some_and(|e| e.pending.is_some()) { return; }
                    s.edit_saved_marks(&key_binding, |e| e.cancel_drawing(), cx);
                } else if matches!(key.key.as_str(), "space" | "enter") && !key.modifiers.shift {
                    if !event.is_held {
                        let text = s.composer.media.note.read(cx).value().to_string();
                        let bounds = *keyboard_bounds.borrow();
                        s.edit_saved_marks(&key_binding, |e| {
                            if e.pending.is_some() && !e.keyboard_drawing { return; }
                            let cursor = e.keyboard_cursor.clone();
                            match e.tool {
                                Tool::Select => {
                                    if let Some(b) = bounds {
                                        e.selected = editor::hit_test(&e.marks, b,
                                            b.x + b.width * cursor.x as f32, b.y + b.height * cursor.y as f32);
                                    }
                                }
                                Tool::Comment => {
                                    e.keyboard_notice = if e.add_comment(cursor, &text) { None } else { Some("Enter a comment of up to 1,000 characters and check the mark limit.") };
                                }
                                _ => { e.toggle_keyboard_drawing(); }
                            }
                        }, cx);
                    }
                } else { return; }
                w.prevent_default();
                cx.stop_propagation();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |s, event: &MouseDownEvent, _, cx| {
                    if disabled {
                        return;
                    }
                    let Some(bounds) = *down.borrow() else {
                        return;
                    };
                    let (x, y) = (f32::from(event.position.x), f32::from(event.position.y));
                    let Some(point) = bounds.normalize(x, y, false) else {
                        return;
                    };
                    let text = s.composer.media.note.read(cx).value().to_string();
                    s.edit_saved_marks(&down_binding,
                        |e| {
                            if e.keyboard_drawing { return; }
                            e.keyboard_notice = None;
                            e.keyboard_cursor = point.clone();
                            match e.tool {
                                Tool::Select => e.selected = editor::hit_test(&e.marks, bounds, x, y),
                                Tool::Comment => { e.add_comment(point, &text); }
                                _ => { if !e.start_drawing(point) { e.keyboard_notice = Some("Drawing could not start. Finish the current stroke or remove an existing mark."); } }
                            }
                        },
                        cx,
                    );
                }),
            )
            .on_mouse_move(cx.listener(move |s, event: &MouseMoveEvent, _, cx| {
                if disabled || !event.dragging() {
                    return;
                }
                let Some(bounds) = *measured.borrow() else {
                    return;
                };
                if let Some(p) = bounds.normalize(
                    f32::from(event.position.x),
                    f32::from(event.position.y),
                    true,
                ) {
                    s.edit_saved_marks(&move_binding, |e| {
                        if !e.keyboard_drawing && e.pending.is_some() {
                            e.keyboard_cursor = p.clone(); e.move_drawing(p);
                        }
                    }, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if !disabled { s.edit_saved_marks(&up_binding, |e| { if !e.keyboard_drawing { e.finish_drawing(); } }, cx); }
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(move |s, _, _, cx| {
                    if !disabled { s.edit_saved_marks(&out_binding, |e| { if !e.keyboard_drawing { e.finish_drawing(); } }, cx); }
                }),
            );
        panel = panel.child(div().id("ordinary.saved.image.canvas").role(Role::Group)
            .aria_label(format!("Annotate {}", preview.name)).relative()
            .w(px(iw * scale)).h(px(ih * scale)).child(canvas))
            .child("Focus the image, then use arrows (Shift for larger steps). Space or Enter selects or places a comment, or starts/finishes a drawing. Escape cancels an unfinished drawing.")
            .child(format!("Cursor: {:.0}% across, {:.0}% down{}", edit.keyboard_cursor.x * 100., edit.keyboard_cursor.y * 100.,
                if edit.keyboard_drawing { " · Drawing in progress" } else { "" })).child(
            Input::new(&self.composer.media.note)
                .aria_label("Image annotation comment")
                .disabled(disabled),
        );
        if let Some(notice) = edit.keyboard_notice {
            panel = panel.child(div().id("ordinary.saved.image.keyboard.status").role(Role::Status).child(notice));
        }
        let note_blank = self.composer.media.note.read(cx).value().trim().is_empty();
        let center_binding = binding.clone();
        panel = panel.child(
            Button::new("ordinary.saved.image.comment.center")
                .label("Place comment at image center")
                .on_activate(
                    disabled || note_blank || edit.marks.len() >= 40,
                    cx.listener(move |s, _, _, cx| {
                        let text = s.composer.media.note.read(cx).value().to_string();
                        s.edit_saved_marks(&center_binding,
                            |e| {
                                e.add_comment(Point { x: 0.5, y: 0.5 }, &text);
                            },
                            cx,
                        );
                    }),
                ),
        );
        if let Some((index, mark)) = edit.selected.and_then(|i|edit.marks.get(i).map(|mark| (i,mark))).filter(|(_,m)|matches!(m,Mark::V0(_))) {
            let reviewed_mark = mark.clone();
            let updated_binding = binding.clone();
            panel=panel.child(Button::new("ordinary.saved.image.comment.update").label("Update selected comment")
                .on_activate(disabled||note_blank,cx.listener(move |s,_,_,cx|{
                    let text=s.composer.media.note.read(cx).value().to_string();
                    s.edit_saved_marks(&updated_binding, |e|{
                        if e.selected == Some(index) && e.marks.get(index).is_some_and(|mark| same_mark(mark, &reviewed_mark)) {e.update_comment(&text);}
                    },cx);
                })));
        }
        let mut tools = div().flex().flex_wrap().gap_1();
        for (i, (name, tool)) in [
            ("Select mark", Tool::Select),
            ("Place comment", Tool::Comment),
            ("Pen", Tool::Pen),
            ("Arrow", Tool::Arrow),
            ("Rectangle", Tool::Rectangle),
        ]
        .into_iter()
        .enumerate()
        {
            let tool_binding = binding.clone();
            tools = tools.child(
                Button::new(("ordinary.saved.image.tool", i))
                    .label(name)
                    .on_activate(
                        disabled || edit.tool == tool,
                        cx.listener(move |s, _, _, cx| {
                            s.edit_saved_marks(&tool_binding,
                                |e| {
                                    e.tool = tool;
                                    e.cancel_drawing();
                                },
                                cx,
                            )
                        }),
                    ),
            );
        }
        let mut colors = div().flex().flex_wrap().gap_1();
        for (i, (name, color)) in [
            ("Red", "#ef4444"),
            ("Blue", "#3b82f6"),
            ("Yellow", "#eab308"),
        ]
        .into_iter()
        .enumerate()
        {
            let color_binding = binding.clone();
            colors = colors.child(
                Button::new(("ordinary.saved.image.color", i))
                    .label(name)
                    .on_activate(
                        disabled || edit.color == color,
                        cx.listener(move |s, _, _, cx| {
                            s.edit_saved_marks(&color_binding, |e| e.color = color.into(), cx)
                        }),
                    ),
            );
        }
        panel = panel.child(tools).child(colors);
        for (index, mark) in edit.marks.iter().enumerate() {
            let mark_binding = binding.clone();
            let reviewed_mark = mark.clone();
            panel = panel.child(
                Button::new(("ordinary.saved.image.select", index))
                    .label(mark_label(mark, index))
                    .on_activate(
                        disabled,
                        cx.listener(move |s, _, _, cx| {
                            s.edit_saved_marks(&mark_binding, |e| { if e.marks.get(index).is_some_and(|mark| same_mark(mark, &reviewed_mark)) { e.selected = Some(index); } }, cx)
                        }),
                    ),
            );
        }
        for (i, name) in ["Delete selected mark", "Undo edit", "Redo edit"]
            .into_iter()
            .enumerate()
        {
            let history_binding = binding.clone();
            let reviewed_selected = edit.selected.and_then(|index| edit.marks.get(index).cloned().map(|mark| (index, mark)));
            panel = panel.child(
                Button::new(("ordinary.saved.image.history", i))
                    .label(name)
                    .on_activate(
                        disabled || (i == 0 && edit.selected.is_none()),
                        cx.listener(move |s, _, _, cx| {
                            s.edit_saved_marks(&history_binding,
                                |e| match i {
                                    0 => {
                                        if reviewed_selected.as_ref().is_some_and(|(index, mark)| e.selected == Some(*index) && e.marks.get(*index).is_some_and(|current| same_mark(current, mark))) {e.delete_selected();}
                                    }
                                    1 => {
                                        e.undo();
                                    }
                                    _ => {
                                        e.redo();
                                    }
                                },
                                cx,
                            )
                        }),
                    ),
            );
        }
        let index = preview.index;
        let id = preview.id.clone();
        let save_binding = binding.clone();
        let cancel_binding = binding;
        panel
            .child(
                Button::new("ordinary.saved.image.save")
                    .label("Save image annotations")
                    .on_activate(
                        disabled || edit.pending.is_some(),
                        cx.listener(move |s, _, w, cx| {
                            if !save_binding.current(s) { return; }
                            let Some(e) = s
                                .composer
                                .media
                                .preview
                                .as_ref()
                                .and_then(|p| p.edit.as_ref()).filter(|e| e.pending.is_none())
                            else {
                                return;
                            };
                            s.change_draft_media(
                                Op::Marks(index, id.clone(), e.marks.clone()),
                                w,
                                cx,
                            );
                        }),
                    ),
            )
            .child(
                Button::new("ordinary.saved.image.cancel")
                    .label("Discard image edits")
                    .on_activate(
                        disabled,
                        cx.listener(move |s, _, _, cx| {
                            if !cancel_binding.current(s) { return; }
                            s.composer.media.preview = None;
                            cx.notify();
                        }),
                    ),
            )
    }
}
