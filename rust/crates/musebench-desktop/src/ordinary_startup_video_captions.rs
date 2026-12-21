//! Caption actions tied to the displayed frame and the current saved revision.
use super::*;
use musebench_core::work::creative_edit::controls::timeline::index::ClipIndex;
use musebench_platform::ordinary_profile::ProfileError;
#[path = "ordinary_startup_video_caption_format.rs"]
mod format;
#[path = "ordinary_startup_video_caption_timing.rs"]
mod timing;
#[path = "ordinary_startup_video_caption_replace.rs"]
mod replace;

pub(super) fn offset_field(
    window: &mut Window, cx: &mut Context<OrdinaryStartupView>,
) -> Entity<InputState> {
    cx.new(|cx| InputState::new(window, cx)
        .placeholder("0")
        .validate(|s, _| {
            s.len() <= 20 && s.matches('.').count() <= 1 &&
                s.bytes().enumerate().all(|(i, b)| b.is_ascii_digit() || b == b'.'
                    || i == 0 && matches!(b, b'-' | b'+'))
        }))
}

// The same delta is applied to every cue, preserving overlaps and durations.
fn align_caption_offset(first: u32, playhead: u32, timebase: u64) -> Option<f64> {
    if timebase == 0 || first == playhead { return None; }
    Some((i64::from(playhead) - i64::from(first)) as f64 / timebase as f64)
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn caption_alignment_uses_bounded_signed_tick_delta() {
    assert_eq!(align_caption_offset(1200, 500, 1000), Some(-0.7));
    assert_eq!(align_caption_offset(500, 1200, 1000), Some(0.7));
    assert_eq!(align_caption_offset(1, 1, 1000), None);
    assert_eq!(align_caption_offset(1, 2, 0), None);
    assert!(align_caption_offset(0, i32::MAX as u32, 1000).is_some());
}

fn current(work: &WorkBrowse, index: &Arc<ClipIndex>) -> bool {
    !work.busy && !work.fenced && !work.has_unsaved()
        && work.objects.as_ref().is_some_and(|p| p.caption_offset.is_some())
        && work.selected.as_ref().and_then(|(_, _, doc)| doc.controls.timeline.as_ref())
            .is_some_and(|t| Arc::ptr_eq(&t.index, index))
}

impl Panel {
    pub(in super::super) fn restore_caption(&mut self, doc: &WorkDocumentRead, id: String) {
        if self.caption_offset.is_some()
            && doc.controls.timeline.as_ref().and_then(|t| t.captions.page_of(&id)) == Some(doc.paragraph_page)
            && doc.controls.reviewed_cues.contains(&id)
            && doc.controls.cues.iter().any(|cue| cue.id == id) {
            self.cues = vec![id];
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CaptionPageFailure { Changed, Unavailable }

fn caption_page_failure(error: ProfileError) -> CaptionPageFailure {
    match error {
        ProfileError::InvalidRequest | ProfileError::IdentityChanged => CaptionPageFailure::Changed,
        _ => CaptionPageFailure::Unavailable,
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn caption_page_distinguishes_changed_owner_from_unavailable_storage() {
    assert_eq!(caption_page_failure(ProfileError::IdentityChanged), CaptionPageFailure::Changed);
    assert_eq!(caption_page_failure(ProfileError::InvalidRequest), CaptionPageFailure::Changed);
    assert_eq!(caption_page_failure(ProfileError::MissingEntry), CaptionPageFailure::Unavailable);
}

// A normal document navigation resets the preview to the beginning.
// Opening a page of overlapping cues keeps the current displayed frame.
fn open_active_page(
    work: &mut WorkBrowse, page: usize, cx: &mut Context<OrdinaryStartupView>,
) {
    let Some((item, revision, doc)) = &work.selected else { return; };
    let Some(t) = &doc.controls.timeline else { return; };
    if !current(work, &t.index) || page == doc.paragraph_page || page >= t.captions.page_count() { return; }
    let (item, revision) = (item.clone(), *revision);
    let expected_item = item.clone();
    let owner = work.owner.clone();
    let generation = work.generation;
    work.busy = true;
    let task = cx.background_executor().spawn(async move {
        // Never wait indefinitely for a previous library operation to release
        // the owner. The UI can retry after that operation finishes.
        let mut slot = owner.try_lock().map_err(|_| CaptionPageFailure::Unavailable)?;
        let library = slot.as_mut().ok_or(CaptionPageFailure::Unavailable)?;
        let doc = library.caption_page(&item, revision, page).map_err(caption_page_failure)?;
        if doc.paragraph_page != page || doc.controls.cues.is_empty() { return Err(CaptionPageFailure::Changed); }
        Ok((item, revision, doc))
    });
    cx.spawn(async move |this, cx| {
        let result = task.await;
        let _ = this.update(cx, |view, cx| {
            let work = &mut view.work;
            if work.generation != generation { return; }
            work.busy = false;
            if !work.selected.as_ref().is_some_and(|(i, r, _)| *i == expected_item && *r == revision) {
                cx.notify();
                return;
            }
            match result {
                Ok((item, revision, doc)) => {
                    work.notice = None;
                    work.selected = Some((item, revision, doc));
                }
                Err(CaptionPageFailure::Changed) => {
                    work.notice = Some("The caption page changed. Reopen the video to refresh it.".into());
                }
                Err(CaptionPageFailure::Unavailable) => {
                    work.notice = Some("The caption page could not be read. Check the library and try again.".into());
                }
            }
            cx.notify();
        });
    }).detach();
    cx.notify();
}

#[derive(Clone, Copy)]
enum FrameEdit { Add, Split, Start, End }

impl FrameEdit {
    fn action(self, cues: &[String], tick: u32) -> Option<Action> {
        if matches!(self, Self::Add) { return Some(Action::AddCaption { tick }); }
        let [id] = cues else { return None; };
        let id = id.clone();
        Some(match self {
            Self::Split => Action::Split { id, tick },
            Self::Start => Action::Start { id, tick },
            Self::End => Action::End { id, tick },
            Self::Add => return None,
        })
    }
}

pub(super) fn controls(
    mut body: Div, panel: &Panel, doc: &WorkDocumentRead, shown: Option<u32>,
    busy: bool, cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let (Some(field), Some(t)) = (&panel.caption_offset, &doc.controls.timeline) else {
        return body;
    };
    let pages = t.captions.page_count();
    if let Some(search) = t.captions.search() {
        body = body.child(replace::controls(search, panel, doc, &t.index, busy, cx));
    }
    // Clips, storyboard scenes and captions share the inspector page. A
    // distant clip can open a page beyond the last caption, even with one cue.
    if pages == 1 && doc.paragraph_page > 0 {
        let index = t.index.clone();
        body = body.child(div().flex().flex_wrap().items_center().gap_2()
            .child("There are no captions on this page.")
            .child(Button::new("work.caption.page.first").label("First caption page")
                .on_activate(busy, cx.listener(move |v, _, _, cx| {
                    if current(&v.work, &index) { open_active_page(&mut v.work, 0, cx); }
                }))));
    } else if let Some(page_input) = panel.caption_page.as_ref().filter(|_| pages > 1) {
        let at = doc.paragraph_page;
        let title = if at < pages {
            format!("Caption page {} of {pages}", at + 1)
        } else {
            format!("There are no captions on this page. Choose a caption page from 1 to {pages}.")
        };
        let mut nav = div().flex().flex_wrap().items_center().gap_2().child(title);
        for (key, label, page) in [
            ("first", "First caption page", 0),
            ("prev", "Previous caption page", at.saturating_sub(1)),
            ("next", "Next caption page", (at + 1).min(pages - 1)),
            ("last", "Last caption page", pages - 1),
        ] {
            if at >= pages && matches!(key, "prev" | "next") { continue; }
            let index = t.index.clone();
            nav = nav.child(Button::new(SharedString::from(format!("work.caption.page.{key}")))
                .label(label).on_activate(busy || at == page, cx.listener(move |v, _, _, cx| {
                    if current(&v.work, &index) { open_active_page(&mut v.work, page, cx); }
                })));
        }
        let index = t.index.clone();
        let input = page_input.clone();
        body = body.child(nav.child(div().w(px(135.)).child(
            Input::new(page_input).aria_label("Caption page number").disabled(busy)
        )).child(Button::new("work.caption.page.go").label("Go to caption page")
            .on_activate(busy, cx.listener(move |v, _, window, cx| {
                if !current(&v.work, &index) || input.update(cx, |i, cx| i.marked_text_range(window, cx).is_some()) { return; }
                let target = input.read(cx).value().parse::<usize>().ok().filter(|n| (1..=pages).contains(n));
                if let Some(number) = target {
                    v.work.notice = None;
                    input.update(cx, |i, cx| i.set_value("", window, cx));
                    open_active_page(&mut v.work, number - 1, cx);
                } else {
                    v.work.notice = Some(format!("Enter a caption page from 1 to {pages}."));
                }
                cx.notify();
            }))));
    }
    let tb = doc.controls.timebase;
    if let Some(tick) = shown {
        let (count, next) = t.captions.active_at(tick, doc.paragraph_page);
        let term = if count == 1 { "caption" } else { "captions" };
        let mut tools = div().flex().flex_wrap().gap_2()
            .child(format!("Displayed frame · {} s · {count} active {term}", seconds(tick, tb)));
        if t.captions.span().is_some() {
            for (key, label, forward) in [
                ("previous", "Previous caption start", false),
                ("next", "Next caption start", true),
            ] {
                let index = t.index.clone();
                let available = t.captions.adjacent_start(tick, forward).is_some();
                tools = tools.child(Button::new(SharedString::from(format!("work.caption.seek.{key}")))
                    .label(label).on_activate(busy || !available, cx.listener(move |v, _, w, cx| {
                        if !current(&v.work, &index) { return; }
                        let Some(at) = v.work.preview_tick() else { return; };
                        let Some((_, _, doc)) = &v.work.selected else { return; };
                        let Some(t) = &doc.controls.timeline else { return; };
                        let Some(start) = t.captions.adjacent_start(at, forward) else { return; };
                        let Some(page) = t.captions.page_starting_at(start, doc.paragraph_page) else { return; };
                        if let Some(panel) = &v.work.objects {
                            panel.seconds.update(cx, |i, cx| i.set_value(seconds(start, tb), w, cx));
                        }
                        v.work.seek_video_frame(v.saved.inputs.work_package(), start, w, cx);
                        open_active_page(&mut v.work, page, cx);
                    })));
            }
        }
        for (key, label, edit, notice) in [
            ("add", "Add caption at playhead", FrameEdit::Add, "Caption added"),
            ("split", "Split selected caption at playhead", FrameEdit::Split, "Caption split"),
            ("start", "Start selected caption at playhead", FrameEdit::Start, "Caption start saved"),
            ("end", "End selected caption at playhead", FrameEdit::End, "Caption end saved"),
        ] {
            let enabled = (!matches!(edit, FrameEdit::Add | FrameEdit::Split) || t.captions.can_add())
                && edit.action(&panel.cues, tick).is_some_and(|a| a.permitted(&doc.controls));
            let selected = panel.cues.first().cloned();
            let index = t.index.clone();
            tools = tools.child(Button::new(SharedString::from(format!("work.caption.frame.{key}")))
                .label(label)
                .on_activate(busy || !enabled, cx.listener(move |v, _, _, cx| {
                    if !current(&v.work, &index) { return; }
                    let Some(tick) = v.work.preview_tick() else { return; };
                    let Some(panel) = &v.work.objects else { return; };
                    if !matches!(edit, FrameEdit::Add) && panel.cues.first() != selected.as_ref() { return; }
                    let Some(action) = edit.action(&panel.cues, tick) else { return; };
                    v.work.apply_direct(v.saved.inputs.work_package(), DirectEdit::Manage(action), notice, cx);
                })));
        }
        if let Some(page) = next {
            let index = t.index.clone();
            tools = tools.child(Button::new("work.caption.frame.page")
                .label(format!("Show active captions on page {}", page + 1))
                .on_activate(busy, cx.listener(move |v, _, _, cx| {
                    if !current(&v.work, &index) { return; }
                    let Some(at) = v.work.preview_tick() else { return; };
                    let Some((_, _, doc)) = &v.work.selected else { return; };
                    let Some(t) = &doc.controls.timeline else { return; };
                    if t.captions.active_at(at, doc.paragraph_page).1 == Some(page) {
                        open_active_page(&mut v.work, page, cx);
                    }
                })));
        }
        let index = t.index.clone();
        body = body.child(tools.child(Button::new("work.caption.frame.use")
            .label("Use playhead time")
            .on_activate(busy, cx.listener(move |v, _, w, cx| {
                if !current(&v.work, &index) { return; }
                if let (Some(panel), Some(at)) = (&v.work.objects, v.work.preview_tick()) {
                    panel.seconds.update(cx, |i, cx| i.set_value(seconds(at, tb), w, cx));
                }
            }))));
        let snapped = t.frame_at(tick, tb).min(t.end);
        if snapped != tick {
            body = body.child(format!("Add and split snap to the nearest frame at {} s.", seconds(snapped, tb)));
        }
        body = timing::active_cues(body, doc, panel, tick, busy, cx);
    }
    if !t.captions.can_add() {
        body = body.child("The video contains 10,000 captions. Merge or delete cues to add more.");
    }
    body = format::controls(body, panel, doc, busy, cx);
    let Some((count, start, end)) = t.captions.span() else { return body; };
    if start == 0 && end == i32::MAX as u32 {
        return body.child("These captions span the full timeline. Adjust the end cues before shifting all captions.");
    }
    let index = t.index.clone();
    let term = if count == 1 { "cue" } else { "cues" };
    let align_index = t.index.clone();
    let align_available = shown.and_then(|tick| align_caption_offset(start, tick, tb))
        .is_some_and(|offset| t.captions.offset(offset, tb).is_some());
    body = body.child(Button::new("work.caption.align-first")
        .label("Align earliest caption to playhead")
        .on_activate(busy || !align_available, cx.listener(move |v, _, _, cx| {
            if !current(&v.work, &align_index) { return; }
            let Some(tick) = v.work.preview_tick() else { return; };
            if Some(tick) != shown { return; }
            let Some((_, _, doc)) = &v.work.selected else { return; };
            let Some(t) = &doc.controls.timeline else { return; };
            let Some((_, first, _)) = t.captions.span() else { return; };
            let Some(change) = align_caption_offset(first, tick, doc.controls.timebase)
                .and_then(|offset| t.captions.offset(offset, doc.controls.timebase)) else {
                v.work.notice = Some("Cannot align captions at this playhead without exceeding the timeline bounds.".into());
                cx.notify(); return;
            };
            v.work.apply_direct(v.saved.inputs.work_package(), DirectEdit::Manage(Action::Timeline(change)),
                "Captions aligned to playhead", cx);
        })))
        .child("All caption pages shift together. Durations and overlaps stay the same.");
    body.child(format!("Offset all captions (seconds) · {count} {term} · {} to {} s",
            seconds(start, tb), seconds(end, tb)))
        .child("Use a negative offset to start earlier. This shifts all pages together.")
        .child(Input::new(field).aria_label("Offset all captions (seconds)").disabled(busy))
        .child(Button::new("work.caption.offset").label("Apply offset to all captions")
            .on_activate(busy, cx.listener(move |v, _, window, cx| {
                if !current(&v.work, &index) { return; }
                let Some(input) = v.work.objects.as_ref().and_then(|p| p.caption_offset.clone()) else { return; };
                if input.update(cx, |i, cx| i.marked_text_range(window, cx).is_some()) { return; }
                let Some((_, _, doc)) = &v.work.selected else { return; };
                let Some(t) = &doc.controls.timeline else { return; };
                let offset = input.read(cx).value().parse::<f64>().ok()
                    .and_then(|s| t.captions.offset(s, tb));
                let Some(change) = offset else {
                    let earliest = if start == 0 { "0".into() } else { format!("-{}", seconds(start, tb)) };
                    v.work.notice = Some(format!(
                        "Enter a nonzero offset from {earliest} to {} seconds that keeps all captions in range.",
                        seconds(i32::MAX as u32 - end, tb)));
                    cx.notify();
                    return;
                };
                v.work.apply_direct(v.saved.inputs.work_package(), DirectEdit::Manage(Action::Timeline(change)),
                    "Caption offset saved", cx);
                if v.work.busy { input.update(cx, |i, cx| i.set_value("", window, cx)); }
            })))
}
