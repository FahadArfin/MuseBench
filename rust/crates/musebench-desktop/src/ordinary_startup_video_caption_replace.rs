//! Cross-page caption replacement. The preview is immutable until the user
//! explicitly returns to editing, and applying it uses one Work history edit.
use super::*;
use gpui_kit::component::input::{Textarea, TextareaState};
use musebench_core::work::creative_edit::controls::timeline::{
    CaptionReplacement, CaptionSearch, Change,
};

struct Form {
    open: bool,
    running: bool,
    find: Entity<TextareaState>,
    replace: Entity<TextareaState>,
    preview: Option<Arc<CaptionReplacement>>,
    error: Option<String>,
    row: usize,
}

#[derive(IntoElement)]
struct Search {
    key: SharedString,
    source: CaptionSearch,
    index: Arc<ClipIndex>,
    session: WeakEntity<InputState>,
    owner: WeakEntity<OrdinaryStartupView>,
    page: usize,
    tb: u64,
    busy: bool,
}

pub(super) fn controls(
    search: &CaptionSearch, panel: &Panel, doc: &WorkDocumentRead, index: &Arc<ClipIndex>,
    busy: bool, cx: &mut Context<OrdinaryStartupView>,
) -> AnyElement {
    Search {
        key: format!("work.caption.replace.{}.{}", panel.seconds.entity_id(), search.revision()).into(),
        source: search.clone(), index: index.clone(), session: panel.seconds.downgrade(),
        page: doc.paragraph_page, tb: doc.controls.timebase, busy, owner: cx.weak_entity(),
    }.into_any_element()
}

fn preview(state: &Entity<Form>, source: &CaptionSearch, find_only: bool, window: &mut Window, cx: &mut App) {
    let form = state.read(cx);
    if !form.open || form.running || form.preview.is_some() { return; }
    let inputs = [form.find.clone(), form.replace.clone()];
    if inputs.iter().any(|i| i.update(cx, |i, cx| i.marked_text_range(window, cx).is_some())) { return; }
    if inputs.iter().take(if find_only { 1 } else { 2 })
        .any(|i| i.read(cx).value().encode_utf16().take(10_001).count() > 10_000) {
        state.update(cx, |form, cx| {
            form.error = Some("Shorten each field to 10,000 characters. Most emoji count as two.".into());
            cx.notify();
        });
        return;
    }
    let find = inputs[0].read(cx).value().to_string();
    let replace = (!find_only).then(|| inputs[1].read(cx).value().to_string());
    let source = source.clone();
    state.update(cx, |form, cx| {
        form.running = true;
        form.error = None;
        form.row = 0;
        cx.notify();
        let job = cx.background_executor().spawn(async move {
            match replace {
                Some(text) => source.preview(&find, &text),
                None => source.find(&find),
            }
        });
        cx.spawn(async move |state, cx| {
            let result = job.await;
            let _ = state.update(cx, |form, cx| {
                form.running = false;
                match result {
                    Ok(plan) => form.preview = Some(Arc::new(plan)),
                    Err(message) => form.error = Some(message),
                }
                cx.notify();
            });
        }).detach();
    });
}

impl RenderOnce for Search {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(self.key, cx, |w, cx| {
            let mut input = |hint: &'static str| cx.new(|cx| TextareaState::new(w, cx)
                .auto_grow(1, 4).placeholder(hint));
            Form {
                open: false, running: false, preview: None, error: None, row: 0,
                find: input("Find exact text"), replace: input("Leave empty to remove matching text"),
            }
        });
        let form = state.read(cx);
        let open = form.open;
        let busy = self.busy || form.running;
        let toggle = state.clone();
        let mut body = div().flex().flex_col().gap_2().w_full().min_w_0()
            .child(Button::new("work.caption.replace.toggle")
                .label(if open { "Close find and replace" } else { "Find and replace in all captions" })
                .on_activate(busy, move |_, _, cx| toggle.update(cx, |form, cx| {
                    form.open = !open;
                    form.preview = None;
                    form.error = None;
                    cx.notify();
                })));
        if !open { return body; }
        let locked = busy || form.preview.is_some();
        body = body.child("Matches exact text, including case, across all caption pages.")
            .child("Find").child(Textarea::new(&form.find).aria_label("Find in all captions").disabled(locked))
            .child("Replace with").child(Textarea::new(&form.replace).aria_label("Caption replacement text").disabled(locked));
        if let Some(error) = &form.error { body = body.child(error.clone()); }
        if form.running { return body.child("Searching all captions…"); }
        let Some(plan) = form.preview.clone() else {
            let source = self.source;
            let finder = source.clone();
            let find_state = state.clone();
            return body.child(div().flex().flex_wrap().gap_2()
                .child(Button::new("work.caption.find.only").label("Find captions")
                    .on_activate(busy, move |_, w, cx| preview(&find_state, &finder, true, w, cx)))
                .child(Button::new("work.caption.replace.preview").label("Preview replacements")
                    .on_activate(busy, move |_, w, cx| preview(&state, &source, false, w, cx))));
        };
        let count = plan.cue_count();
        let matches = plan.match_count();
        let row = form.row;
        let Some((number, page, start, hits, before, after)) = plan.row(row) else { return body; };
        let verb = if form.replace.read(cx).value().is_empty() { "Remove" } else { "Replace" };
        let found = if matches == 1 { "match" } else { "matches" };
        let cues = if count == 1 { "caption" } else { "captions" };
        let Some(end) = plan.end_tick(row) else { return body; };
        let mode = if plan.read_only() { "Find only" } else { "Replacement preview" };
        let status = format!("{mode} · {matches} {found} in {count} {cues} · Reviewing {} of {count}", row + 1);
        body = body.child(div().id("work.caption.find.status").role(Role::Status)
                .aria_label(status.clone()).child(status))
            .child(format!("Caption {number} · Page {} · {} to {} s · {} {}", page + 1,
                seconds(start, self.tb), seconds(end, self.tb), hits, if hits == 1 { "match" } else { "matches" }));
        let sections = [(if plan.read_only() { "Caption" } else { "Before" }, before), ("After", after)];
        for (name, text) in sections.into_iter().take(if plan.read_only() { 1 } else { 2 }) {
            body = body.child(name).child(div().id(SharedString::from(format!("work.caption.replace.{name}.{row}")))
                .w_full().min_w_0().max_h(px(140.)).overflow_y_scroll().p_2()
                .child(if text.trim().is_empty() { "(blank)".into() } else { text.to_owned() }));
        }
        let mut tools = div().flex().flex_wrap().gap_2();
        for (key, label, target) in [
            ("first", "First result", 0), ("previous", "Previous result", row.saturating_sub(1)),
            ("next", "Next result", (row + 1).min(count - 1)), ("last", "Last result", count - 1),
        ] {
            if count == 1 { break; }
            let navigate = state.clone();
            tools = tools.child(Button::new(SharedString::from(format!("work.caption.replace.{key}")))
                .label(label).on_activate(busy || row == target, move |_, _, cx| {
                    navigate.update(cx, |form, cx| {
                        if form.preview.as_ref().is_some_and(|p| target < p.cue_count()) {
                            form.row = target;
                            cx.notify();
                        }
                    });
                }));
        }
        let owner = self.owner.clone();
        let index = self.index.clone();
        let session = self.session.entity_id();
        let target = plan.clone();
        let results = state.clone();
        tools = tools.child(Button::new("work.caption.find.seek").label("Show match at playhead")
            .on_activate(busy, move |_, window, cx| {
                let form = results.read(cx);
                if !form.open || form.running || form.row != row
                    || !form.preview.as_ref().is_some_and(|p| Arc::ptr_eq(p, &target)) { return; }
                let _ = owner.update(cx, |v, cx| {
                    if !current(&v.work, &index) { return; }
                    let Some(panel) = &v.work.objects else { return; };
                    if panel.seconds.entity_id() != session
                        || panel.seconds.update(cx, |field, cx| field.marked_text_range(window, cx).is_some()) {
                        return;
                    }
                    let Some((_, _, doc)) = &v.work.selected else { return; };
                    let Some(timeline) = doc.controls.timeline.as_ref() else { return; };
                    let Some((page, tick, _)) = target.seek_target(timeline, row) else { return; };
                    let tb = doc.controls.timebase;
                    panel.seconds.update(cx, |field, cx| field.set_value(seconds(tick, tb), window, cx));
                    v.work.seek_video_frame(v.saved.inputs.work_package(), tick, window, cx);
                    open_active_page(&mut v.work, page, cx);
                    cx.notify();
                });
            }));
        let owner = self.owner.clone();
        let index = self.index.clone();
        if page != self.page {
            tools = tools.child(Button::new("work.caption.replace.page").label(format!("Open caption page {}", page + 1))
                .on_activate(busy, move |_, _, cx| {
                    let _ = owner.update(cx, |v, cx| {
                        if current(&v.work, &index) { open_active_page(&mut v.work, page, cx); }
                    });
                }));
        }
        let edit = state.clone();
        body = body.child(tools).child(Button::new("work.caption.replace.edit").label("Edit search")
            .on_activate(busy, move |_, _, cx| edit.update(cx, |form, cx| {
                form.preview = None;
                cx.notify();
            })));
        if plan.read_only() { return body; }
        if let Some(issue) = plan.issue() { return body.child(issue.to_owned()); }
        body.child("All matching captions will change together. Undo restores their previous text.")
            .child(Button::new("work.caption.replace.apply").label(format!("{verb} all {matches} {found}"))
                .on_activate(busy, move |_, _, cx| {
                    let form = state.read(cx);
                    if !form.preview.as_ref().is_some_and(|p| Arc::ptr_eq(p, &plan)) { return; }
                    if !plan.matches_query(&form.find.read(cx).value(), &form.replace.read(cx).value()) {
                        state.update(cx, |form, cx| {
                            form.preview = None;
                            form.error = Some("The search changed. Preview the new replacements before applying.".into());
                            cx.notify();
                        });
                        return;
                    }
                    let _ = self.owner.update(cx, |v, cx| {
                        if !current(&v.work, &self.index) || !v.work.objects.as_ref()
                            .is_some_and(|p| p.seconds.entity_id() == self.session.entity_id()) { return; }
                        let change = Change::ReplaceCaptionText((*plan).clone());
                        v.work.apply_direct(v.saved.inputs.work_package(),
                            DirectEdit::Manage(Action::Timeline(change)), "Caption text updated", cx);
                    });
                }))
    }
}
