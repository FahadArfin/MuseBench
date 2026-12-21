//! A local source selection. Only the PNG writer and the existing rectangular
//! crop action consume it. It is never sent to an image provider.
use super::*;
use musebench_core::work::creative_edit::controls::image_adjustments::selection::SelectionEditor;
use std::{cell::Cell, rc::Rc};
use gpui_kit::component::ActiveTheme;

pub(super) struct Tool {
    pub(super) open: bool,
    pub(super) rendering: bool,
    history: SelectionEditor,
    size: [u32; 2],
    erase: bool,
    radius: u32,
    generation: u64,
    result: Option<(Texture, Texture, Option<Crop>)>,
    drawing: Option<Bounds<Pixels>>,
    cursor: [f64; 2],
    focus: FocusHandle,
    limited: bool,
}

impl Tool {
    fn new(source: &pixels::Source, cx: &mut Context<OrdinaryStartupView>) -> Option<Self> {
        let size = [source.width, source.height];
        Some(Self {
            history: SelectionEditor::new(BrushSelection::new(source.asset.clone(), size[0], size[1])?),
            open: false, rendering: false, erase: false, size,
            radius: (size[0].min(size[1]) / 20).max(1),
            generation: 0, result: None, drawing: None, limited: false,
            cursor: size.map(|v| f64::from(v) / 2.), focus: cx.focus_handle(),
        })
    }

    fn crop(&self) -> Option<Crop> {
        if self.rendering || self.drawing.is_some() { return None; }
        self.result.as_ref()?.2
    }

    pub(super) fn exportable(&self) -> Option<&BrushSelection> {
        (self.open && self.crop().is_some() && self.size[0] as usize * self.size[1] as usize <= MAX_PIXELS)
            .then_some(self.history.mask())
    }

    fn pointer(&self, bounds: Bounds<Pixels>, p: Point<Pixels>) -> Option<[f64; 2]> {
        let u = f64::from(f32::from(p.x - bounds.left())) / f64::from(f32::from(bounds.size.width));
        let v = f64::from(f32::from(p.y - bounds.top())) / f64::from(f32::from(bounds.size.height));
        if !u.is_finite() || !v.is_finite() { return None; }
        Some([u.clamp(0., 1.) * f64::from(self.size[0]), v.clamp(0., 1.) * f64::from(self.size[1])])
    }
}

fn preview<'a>(v: &'a mut OrdinaryStartupView, token: &Token) -> Option<&'a mut Preview> {
    let editor = current(v, token)?.photo.as_mut()?;
    if editor.loading || editor.sources.loading { return None; }
    editor.preview.as_mut()
}

// At most one mask renderer runs per source. A completed frame may give
// immediate feedback while the next one catches up, but crop and export are
// unavailable until the latest stroke and feather settings have rendered.
fn render(view: &mut OrdinaryStartupView, token: &Token, cx: &mut Context<OrdinaryStartupView>) {
    let Some(p) = preview(view, token) else { return; };
    let Some(tool) = p.cutout.as_mut() else { return; };
    if tool.rendering || !tool.open { return; }
    tool.rendering = true;
    let generation = tool.generation;
    let mask = tool.history.mask().clone();
    let source = p.source.clone();
    let active = token.clone();
    let token = token.clone();
    let pending = surface_preview::VisualJob::from_counter(view.work.visual_jobs.clone());
    let work = cx.background_executor().spawn(async move {
        let _pending = pending;
        let frame = source.cutout(&mask, &active);
        (source, frame)
    });
    cx.spawn(async move |this, cx| {
        let (source, frame) = work.await;
        let _ = this.update(cx, |v, cx| {
            let Some(p) = preview(v, &token) else { return; };
            if !Arc::ptr_eq(&source, &p.source) { return; }
            let Some(tool) = p.cutout.as_mut() else { return; };
            tool.rendering = false;
            tool.result = frame.map(|(a, b, bounds)| (texture(a, cx), texture(b, cx), bounds));
            if generation != tool.generation { render(v, &token, cx); }
            cx.notify();
        });
    }).detach();
}

#[derive(Clone, Copy)]
enum Edit {
    Toggle, Brush(bool), Radius(bool), Feather(i32), Invert, Undo, Redo, Clear(bool),
    Start(Bounds<Pixels>, Point<Pixels>), Move(Point<Pixels>, bool),
    Hover(Bounds<Pixels>, Point<Pixels>), Step(usize, f64), Dab, Cancel,
}

fn edit(view: &mut OrdinaryStartupView, token: &Token, action: Edit, cx: &mut Context<OrdinaryStartupView>) {
    if matches!(action, Edit::Toggle) {
        let Some(editor) = current(view, token).and_then(|d| d.photo.as_mut()) else { return; };
        editor.comparing = false;
        editor.gesture = None;
        editor.sources.rows = None;
    }
    let Some(p) = preview(view, token) else { return; };
    if p.cutout.is_none() && matches!(action, Edit::Toggle) {
        p.cutout = Tool::new(&p.source, cx);
    }
    let Some(tool) = p.cutout.as_mut() else { return; };
    if !tool.open && !matches!(action, Edit::Toggle) { return; }
    if tool.drawing.is_some() && !matches!(action, Edit::Move(..) | Edit::Cancel | Edit::Undo | Edit::Redo | Edit::Hover(..)) {
        tool.drawing = None;
        tool.history.finish();
    }
    let changed = match action {
        Edit::Toggle => {
            if tool.rendering { return; }
            tool.open = !tool.open;
            tool.drawing = None;
            tool.open && tool.result.is_none()
        }
        Edit::Brush(erase) => { tool.erase = erase; false }
        Edit::Radius(grow) => {
            let step = (tool.radius / 4).max(1);
            tool.radius = if grow { tool.radius + step } else { tool.radius.saturating_sub(step) }
                .clamp(1, tool.size[0].max(tool.size[1]));
            false
        }
        Edit::Feather(delta) => {
            tool.history.set_feather((tool.history.mask().feather() as i32 + delta).clamp(0, 256) as u32);
            true
        }
        Edit::Invert => { tool.history.invert(); true }
        Edit::Clear(all) => {
            tool.history.clear(all);
            tool.limited = false;
            tool.drawing = None;
            true
        }
        Edit::Undo | Edit::Cancel => {
            if matches!(action, Edit::Cancel) && tool.drawing.is_none() { return; }
            tool.drawing = None;
            tool.limited = false;
            if matches!(action, Edit::Cancel) { tool.history.cancel() } else { tool.history.undo() }
        }
        Edit::Redo => {
            if !tool.history.redo() { return; }
            tool.limited = false;
            true
        }
        Edit::Step(axis, direction) => {
            tool.cursor[axis] = (tool.cursor[axis] + direction)
                .clamp(0., f64::from(tool.size[axis]));
            false
        }
        Edit::Hover(bounds, point) => {
            if tool.drawing.is_some() { return; }
            let Some(next) = tool.pointer(bounds, point) else { return; };
            if next == tool.cursor { return; }
            tool.cursor = next;
            false
        }
        Edit::Start(_, _) | Edit::Dab => {
            tool.drawing = None;
            if let Edit::Start(bounds, at) = action {
                let Some(point) = tool.pointer(bounds, at) else { return; };
                tool.cursor = point;
                tool.drawing = Some(bounds);
            }
            tool.limited = !tool.history.begin(tool.cursor, tool.radius, tool.erase);
            if tool.limited { tool.drawing = None; }
            if tool.drawing.is_none() { tool.history.finish(); }
            !tool.limited
        }
        Edit::Move(point, release) => {
            let Some(b) = tool.drawing else { return; };
            if release { tool.drawing = None; }
            let at = tool.pointer(b, point).unwrap_or(tool.cursor);
            let changed = tool.cursor != at;
            tool.cursor = at;
            tool.limited = changed && !tool.history.extend(at);
            if tool.limited { tool.drawing = None; }
            if tool.drawing.is_none() { tool.history.finish(); }
            !tool.limited && changed
        }
    };
    if changed {
        tool.generation = tool.generation.wrapping_add(1);
        if let Some(editor) = current(view, token).and_then(|d| d.photo.as_mut()) {
            editor.sources.message = None;
        }
        render(view, token, cx);
    }
    cx.notify();
}

fn brush_surface(
    tool: &Tool, image: &Texture, token: &Token, disabled: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Stateful<Div> {
    let measured = Rc::new(Cell::new(None));
    let bounds = measured.clone();
    let hover = measured.clone();
    let [x, y] = tool.cursor;
    let [width, height] = tool.size;
    let radius = tool.radius;
    let cursor = gpui_kit::canvas(move |b, _, _| measured.set(Some(b)), move |b, _, w, _| {
        let sx = f32::from(b.size.width) / width as f32;
        let sy = f32::from(b.size.height) / height as f32;
        let center = point(b.left() + px(x as f32 * sx), b.top() + px(y as f32 * sy));
        let r = (radius as f32 * sx).max(2.);
        for i in 0..48 {
            let (sin, cos) = (i as f32 * std::f32::consts::TAU / 48.).sin_cos();
            let pos = point(center.x + px(cos * r - 1.), center.y + px(sin * r - 1.));
            w.paint_quad(fill(Bounds::new(pos, gpui_kit::size(px(2.), px(2.))),
                rgb(if i % 2 == 0 { 0xffffff } else { 0x153331 })));
        }
    }).absolute().top_0().left_0().size_full();
    let surface = controls::picture(image, cx).id("work.photo.selection.canvas").role(Role::Group)
        .aria_label("Paint on the source. Arrows move the brush. Space makes a mark. Escape cancels the current stroke. Ctrl+Z to undo, Ctrl+Y to redo.")
        .child(cursor);
    if disabled { return surface; }
    let focus = tool.focus.clone();
    let down = token.clone();
    let moving = token.clone();
    let up = token.clone();
    let keys = token.clone();
    let keyboard_focus = focus.clone();
    let release = move |v: &mut OrdinaryStartupView, e: &MouseUpEvent, _: &mut Window, cx: &mut Context<OrdinaryStartupView>| {
        edit(v, &up, Edit::Move(e.position, true), cx);
    };
    surface.track_focus(&crate::accessibility::tab_target(&focus, true)).cursor_pointer()
        .focus_visible(|s| s.border_1().border_color(cx.theme().ring))
        .on_mouse_down(MouseButton::Left, cx.listener(move |v, e: &MouseDownEvent, w, cx| {
            if let Some(b) = bounds.get() {
                focus.focus(w, cx);
                edit(v, &down, Edit::Start(b, e.position), cx);
                cx.stop_propagation();
            }
        }))
        .on_mouse_move(cx.listener(move |v, e: &MouseMoveEvent, _, cx| {
            if e.dragging() {
                edit(v, &moving, Edit::Move(e.position, false), cx);
            } else if let Some(b) = hover.get() {
                edit(v, &moving, Edit::Hover(b, e.position), cx);
            }
        }))
        .on_mouse_up(MouseButton::Left, cx.listener(release.clone()))
        .on_mouse_up_out(MouseButton::Left, cx.listener(release))
        .on_key_down(cx.listener(move |v, e: &KeyDownEvent, window, cx| {
            let key = &e.keystroke;
            if key.modifiers.alt || key.modifiers.platform || !keyboard_focus.is_focused(window)
                || !window.is_window_active() || crate::ordinary_startup_view::native_composition()
            { return; }
            if key.modifiers.control {
                let command = match (key.key.as_str(), key.modifiers.shift) {
                    ("z", false) => Edit::Undo,
                    ("z", true) | ("y", false) => Edit::Redo,
                    _ => return,
                };
                if !e.is_held && !e.prefer_character_input {
                    edit(v, &keys, command, cx);
                }
                window.prevent_default();
                cx.stop_propagation();
                return;
            }
            let step = if key.modifiers.shift { 10. } else { 1. };
            let action = match key.key.as_str() {
                "left" => Edit::Step(0, -step), "right" => Edit::Step(0, step),
                "up" => Edit::Step(1, -step), "down" => Edit::Step(1, step),
                "space" => Edit::Dab, "escape" => Edit::Cancel,
                _ => return,
            };
            edit(v, &keys, action, cx);
            cx.stop_propagation();
        }))
}

pub(super) fn tools(
    editor: &Editor, p: &Preview, disabled: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let busy = disabled || editor.loading || editor.sources.loading;
    let active = p.cutout.as_ref().filter(|t| t.open);
    let toggle = editor.active.clone();
    let mut panel = div().flex().flex_col().gap_2().min_w_0()
        .child(Button::new("work.photo.selection.toggle")
            .label(if active.is_some() { "Back to adjustments" } else { "Paint a cutout" })
            .on_activate(busy || active.is_some_and(|t| t.rendering), cx.listener(move |v, _, _, cx| {
                edit(v, &toggle, Edit::Toggle, cx);
            })));
    let Some(tool) = active else {
        if p.cutout.as_ref().is_some_and(|t| t.history.mask().count() > 0 || t.history.mask().inverted()) {
            panel = panel.child("A cutout is available in this editor. Save it as PNG before applying changes, replacing the image or closing.");
        }
        return panel;
    };
    let mask = tool.history.mask();
    let tool_name = if tool.erase { "Eraser" } else { "Brush" };
    panel = panel.child(format!("{tool_name} · {} px radius · {} px feather · {} strokes{}",
        tool.radius, mask.feather(), mask.count(), if mask.inverted() { " · Inverted" } else { "" }));
    let mut row = div().flex().flex_wrap().gap_2();
    for (index, (label, action, blocked)) in [
        ("Brush", Edit::Brush(false), !tool.erase),
        ("Erase", Edit::Brush(true), tool.erase),
        ("Smaller", Edit::Radius(false), tool.radius == 1),
        ("Larger", Edit::Radius(true), tool.radius >= tool.size[0].max(tool.size[1])),
        ("Less feather", Edit::Feather(-4), mask.feather() == 0),
        ("More feather", Edit::Feather(4), mask.feather() == 256),
        ("Invert selection", Edit::Invert, false),
        ("Undo selection change", Edit::Undo, !tool.history.can_undo()),
        ("Select all", Edit::Clear(true), false),
        ("Clear", Edit::Clear(false), false),
        ("Redo selection change", Edit::Redo, !tool.history.can_redo()),
    ].into_iter().enumerate() {
        let token = editor.active.clone();
        row = row.child(Button::new(("work.photo.selection.tool", index)).label(label)
            .on_activate(busy || blocked, cx.listener(move |v, _, _, cx| edit(v, &token, action, cx))));
    }
    let overlay = tool.result.as_ref().map(|(a, _, _)| a).unwrap_or(&p.original);
    let mut images = div().flex().flex_wrap().gap_2().child(div().flex().flex_col()
        .gap_1().w(px(360.)).max_w_full().child("Paint on the source · green marks selected pixels")
        .child(brush_surface(tool, overlay, &editor.active, busy, cx)));
    if let Some((_, cut, _)) = &tool.result {
        images = images.child(div().flex().flex_col().gap_1().w(px(360.)).max_w_full()
            .child(format!("Cutout · {} × {} px", tool.size[0], tool.size[1]))
            .child(controls::picture(cut, cx)));
    }
    panel = panel.child(row).child(images).child(div().text_sm()
        .child("Drag to paint. Arrow keys move by one pixel or ten with Shift. Space makes one mark. Escape cancels a stroke. Ctrl+Z undoes a selection change. Ctrl+Y or Ctrl+Shift+Z redoes it."));
    if tool.limited {
        panel = panel.child("Stroke limit reached. Undo a stroke or clear the selection.");
    }
    if tool.rendering {
        panel = panel.child("Updating selection…");
    } else if tool.result.is_none() {
        panel = panel.child("This selection is too complex to preview. Undo a stroke or clear the selection.");
    }
    if tool.size[0] as usize * tool.size[1] as usize > MAX_PIXELS {
        panel = panel.child("PNG cutouts support sources up to 16 megapixels. Cropping is still available.");
    }
    let save = editor.active.clone();
    let crop = editor.active.clone();
    panel.child(div().flex().flex_wrap().gap_2()
        .child(Button::new("work.photo.selection.save").label("Save cutout PNG to workspace")
            .on_activate(busy || p.rendering || tool.exportable().is_none(), cx.listener(move |v, _, _, cx| {
                sources::export(v, &save, true, cx);
            })))
        .child(Button::new("work.photo.selection.crop").label("Crop to selection bounds")
            .on_activate(busy || tool.crop().is_none(), cx.listener(move |v, _, w, cx| {
                let Some(draft) = current(v, &crop) else { return; };
                if draft.inputs.iter().any(|input| input.update(cx, |i, cx|
                    i.marked_text_range(w, cx).is_some())) { return; }
                let Some(tool) = preview(v, &crop).and_then(|p| p.cutout.as_mut()).filter(|t| t.open)
                    else { return; };
                let Some(bounds) = tool.crop() else { return; };
                tool.open = false;
                controls::write(v, &crop, 0, &bounds.0, w, cx);
            }))))
        .child(div().text_sm().child("PNG uses the original source before layer adjustments. Cropping uses the rectangle around the preview selection. Only the crop can be applied to the project."))
}
