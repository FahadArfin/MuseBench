//! Direct appearance controls in the native captions panel. The single-cue
//! shortcuts and free-form fields use the same saved style validation.
use super::*;
use musebench_core::work::creative_edit::controls::{Cue, caption_style::Field};
#[path = "ordinary_startup_video_caption_color.rs"]
mod color;

fn tint(hex: &str) -> Option<u32> {
    let digits = hex.strip_prefix('#')?;
    let color = u32::from_str_radix(digits, 16).ok()?;
    match digits.len() {
        6 => Some((color << 8) | 0xff),
        8 => Some(color),
        _ => None,
    }
}

fn choices(
    cue: &Cue, field: Field, title: &'static str, values: &[(&'static str, &'static str)],
    doc: &WorkDocumentRead, index: &Arc<ClipIndex>, busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let mut row = div().flex().flex_wrap().items_center().gap_2().child(title);
    for &(label, value) in values {
        let id = cue.id.clone();
        let index = index.clone();
        let change = Action::CaptionStyle { id: id.clone(), field, input: value.into() };
        let enabled = change.permitted(&doc.controls);
        let key = format!("work.caption.quick.{}.{}", field.key(), label);
        let mut choice = div().flex().items_center().gap_1();
        if let Some(color) = tint(value) {
            choice = choice.child(div().w(px(16.)).h(px(16.)).rounded_sm()
                .border_1().border_color(rgb(0x858b97)).bg(rgba(color)));
        }
        row = row.child(choice.child(Button::new(SharedString::from(key)).label(label)
            .accessibility_label(format!("{title} · {label}"))
            .on_activate(busy || !enabled, cx.listener(move |v, _, _, cx| {
                if !current(&v.work, &index) || !v.work.objects.as_ref()
                    .is_some_and(|p| p.cues.len() == 1 && p.cues[0] == id) { return; }
                let action = Action::CaptionStyle { id: id.clone(), field, input: value.into() };
                v.work.apply_direct(v.saved.inputs.work_package(), DirectEdit::Manage(action),
                    "Caption style saved", cx);
            }))));
    }
    row
}

pub(super) fn controls(
    mut body: Div, panel: &Panel, doc: &WorkDocumentRead, busy: bool,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let Some(t) = &doc.controls.timeline else { return body; };
    let Some((count, _, _)) = t.captions.span() else { return body; };
    let mut tools = div().flex().flex_wrap().gap_2();
    if doc.controls.cues.iter().any(|cue| !panel.cues.contains(&cue.id)) {
        let index = t.index.clone();
        let ids = doc.controls.cues.iter().map(|cue| cue.id.clone()).collect::<Vec<_>>();
        tools = tools.child(Button::new("work.caption.select.page").label("Select captions on this page")
            .on_activate(busy, cx.listener(move |v, _, _, cx| {
                if !current(&v.work, &index) { return; }
                let Some(panel) = v.work.objects.as_mut() else { return; };
                for id in &ids {
                    if !panel.cues.contains(id) { panel.cues.push(id.clone()); }
                }
                cx.notify();
            })));
    }
    let Some(source) = panel.cues.first() else { return body.child(tools); };
    let index = t.index.clone();
    tools = tools.child(Button::new("work.caption.clear.selection").label("Clear caption selection")
        .on_activate(busy, cx.listener(move |v, _, _, cx| {
            if !current(&v.work, &index) { return; }
            if let Some(panel) = v.work.objects.as_mut() { panel.cues.clear(); }
            cx.notify();
        })));
    body = body.child(tools);
    let Some(cue) = doc.controls.cues.iter().find(|c| &c.id == source) else {
        let Some(page) = t.captions.page_of(source) else { return body; };
        let index = t.index.clone();
        let source = source.clone();
        return body.child(Button::new("work.caption.selection.page")
            .label(format!("Show first selected caption on page {}", page + 1))
            .on_activate(busy, cx.listener(move |v, _, _, cx| {
                if !current(&v.work, &index) || !v.work.objects.as_ref()
                    .is_some_and(|p| p.cues.first() == Some(&source)) { return; }
                open_active_page(&mut v.work, page, cx);
            })));
    };
    let single = panel.cues.len() == 1;
    let title = if single { "Selected caption" } else { "Copy style from the first selection" };
    let tb = doc.controls.timebase;
    body = body.child(format!("{title} · {} to {} s · {} s long · {}",
        seconds(cue.start, tb), seconds(cue.end, tb), seconds(cue.end - cue.start, tb), cue.text));
    if single {
        body = timing::boundaries(body, cue, tb, panel, &t.index, busy, cx);
    }
    let style = &cue.style;
    if let (Some(fg), Some(bg)) = (
        style["color"].as_str().and_then(tint), style["background"].as_str().and_then(tint),
    ) {
        let sample = div().px_2().py_1().bg(rgba(bg)).text_color(rgba(fg)).child(cue.text.clone());
        body = body.child(div().flex().flex_wrap().items_center().gap_2()
            .child(sample).child(format!("Size {} · {} · Safe area {}%",
                style["fontSize"], style["position"].as_str().unwrap_or_default(),
                Field::SafeArea.current(style).unwrap_or_default())));
        if single {
            body = body.child(color::picker(cue, [fg, bg], panel, &t.index, busy, cx));
        }
    }
    if single {
        for (field, label, options) in [
            (Field::Position, "Position", &[("Top", "top"), ("Center", "center"), ("Bottom", "bottom")][..]),
            (Field::Color, "Text color", &[("White", "#ffffff"), ("Black", "#000000"),
                ("Yellow", "#ffe363"), ("Cyan", "#7eeaff")][..]),
            (Field::Background, "Background", &[("Black", "#000000"), ("White", "#ffffff"),
                ("Dim", "#00000099"), ("Transparent", "#00000000")][..]),
            (Field::FontSize, "Font size", &[("24", "24"), ("36", "36"), ("48", "48"),
                ("64", "64"), ("80", "80")][..]),
            (Field::SafeArea, "Safe area", &[("0%", "0"), ("5%", "5"), ("10%", "10"),
                ("15%", "15"), ("20%", "20")][..]),
        ] {
            body = body.child(choices(cue, field, label, options, doc, &t.index, busy, cx));
        }
    }
    if count < 2 { return body; }
    let different = t.caption_styles_differ(&panel.cues, single);
    let scope = if single {
        format!("all {count} captions across all pages")
    } else {
        format!("{} selected captions", panel.cues.len())
    };
    let index = t.index.clone();
    let selected = panel.cues.clone();
    body.child("Copying changes only size, safe area, position and colors. Text and timing stay unchanged.")
        .child(Button::new("work.caption.style.copy").label(format!("Apply this style to {scope}"))
            .on_activate(busy || !different, cx.listener(move |v, _, _, cx| {
                if !current(&v.work, &index) { return; }
                let Some(panel) = &v.work.objects else { return; };
                if panel.cues != selected { return; }
                let Some((_, _, doc)) = &v.work.selected else { return; };
                let Some(t) = &doc.controls.timeline else { return; };
                if !selected.iter().all(|id| doc.controls.reviewed_cues.contains(id)) { return; }
                let Some(change) = t.copy_caption_style(&selected, single) else { return; };
                v.work.apply_direct(v.saved.inputs.work_package(),
                    DirectEdit::Manage(Action::Timeline(change)), "Caption styles copied", cx);
            })))
}
