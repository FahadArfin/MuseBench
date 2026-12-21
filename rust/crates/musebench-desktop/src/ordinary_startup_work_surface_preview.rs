use super::*;
use crate::ordinary_startup_view::Section;
use crate::work_document_export::preview_audio::{PlaybackStatus, Prepared as PreparedAudio};
use crate::work_document_export::video_playback::{
    Playback as VideoReader, Prepared as PreparedFrames,
};
type SharedVideoReader = Arc<std::sync::Mutex<VideoReader>>;
use gpui_kit::component::input::{Input, InputState};
use musebench_platform::ordinary_profile::WorkSaveError;
use std::sync::atomic::{AtomicBool, Ordering};

#[path = "ordinary_startup_work_canvas.rs"]
mod board_input;

// Preview jobs run on the background executor. Never queue behind another
// reader or library operation after the view has been canceled.
fn try_preview_lock<T>(mutex: &std::sync::Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, WorkSaveError> {
    mutex.try_lock().map_err(|_| WorkSaveError::Rejected)
}
fn motion_zoom_steps(zoom: f64) -> (i32, i32) {
    let tenths = zoom * 10.;
    ((tenths.ceil() as i32).saturating_sub(1).clamp(1, 20),
     (tenths.floor() as i32).saturating_add(1).clamp(1, 20))
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn motion_zoom_steps_are_bounded_for_extreme_input() {
    assert_eq!(motion_zoom_steps(1.0), (9, 11));
    assert_eq!(motion_zoom_steps(f64::INFINITY), (20, 20));
    assert_eq!(motion_zoom_steps(f64::NEG_INFINITY), (1, 1));
    assert_eq!(motion_zoom_steps(f64::NAN), (1, 1));
}

pub(super) struct Preview {
    focus: FocusHandle,
    gesture: Option<board_input::Gesture>,
    snap: bool,
    item: String,
    revision: u64,
    target: Target,
    time_input: Option<Entity<InputState>>,
    active: Arc<AtomicBool>,
    image: Option<Entity<Arc<RenderImage>>>,
    shown_tick: Option<u64>,
    rendering: bool,
    playing: Option<Arc<PlaybackSession>>,
    zoom: f64,
    guides: bool,
    message: Option<String>,
}
struct PlaybackSession {
    active: Arc<AtomicBool>,
    preparing: AtomicBool,
}
impl PlaybackSession {
    fn new(video: bool) -> Self {
        Self {
            active: Arc::new(AtomicBool::new(true)),
            preparing: AtomicBool::new(video),
        }
    }
    fn cancel(&self) {
        self.active.store(false, Ordering::Release);
    }
}
impl Preview {
    fn stop_playback(&mut self) {
        if let Some(session) = self.playing.take() {
            session.cancel();
        }
    }
}
impl Drop for Preview {
    fn drop(&mut self) {
        self.stop_playback();
        self.active.store(false, Ordering::Release);
    }
}
#[derive(Clone, PartialEq)]
enum Target {
    Surface { id: String, original_images: bool },
    Tick(u64),
}
impl Target {
    fn for_document(doc: &WorkDocumentRead) -> Option<Self> {
        if doc.controls.preview_clock().is_some() {
            return Some(Self::Tick(0));
        }
        doc.controls
            .slide
            .as_ref()
            .map(|s| Self::Surface {
                id: s.id.clone(),
                original_images: false,
            })
            .or_else(|| {
                doc.controls.canvas().map(|b| Self::Surface {
                    id: b.active.clone(),
                    original_images: false,
                })
            })
    }
    fn matches(&self, doc: &WorkDocumentRead) -> bool {
        match self {
            Self::Tick(t) => doc
                .controls
                .preview_clock()
                .is_some_and(|(_, last)| *t <= last),
            Self::Surface {
                id,
                original_images,
            } => {
                (!*original_images || doc.kind == "image")
                    && matches!(Self::for_document(doc),Some(Self::Surface{id:active,..}) if active==*id)
            }
        }
    }
}
pub(super) struct VisualJob(Arc<std::sync::atomic::AtomicUsize>);
impl VisualJob {
    fn begin(work: &WorkBrowse) -> Self {
        Self::from_counter(work.visual_jobs.clone())
    }
    pub(super) fn from_counter(counter:Arc<std::sync::atomic::AtomicUsize>)->Self{
        counter.fetch_add(1,Ordering::AcqRel);
        Self(counter)
    }
}
impl Drop for VisualJob {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}
impl WorkBrowse {
    pub(super) fn seek_video_frame(&mut self, package: WorkPackage, tick: u32, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some((_,_,doc))=&self.selected else{return;};
        if doc.kind!="video" || self.busy || self.fenced || self.has_unsaved(){return;}
        let Some((tb,last))=doc.controls.preview_clock() else{return;};
        // Seeking replaces the playback owner and pauses any current stream.
        let tick=u64::from(tick).min(last);
        let field=self.visual.as_ref().and_then(|f|f.time_input.clone()).unwrap_or_else(||cx.new(|cx|InputState::new(window,cx)));
        field.update(cx,|i,cx|i.set_value((tick as f64/tb as f64).to_string(),window,cx));
        self.show_surface(package, Target::Tick(tick), Some(field), cx);
    }
    pub(super) fn seek_motion_frame(&mut self, package: WorkPackage, tick: u32, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let Some((_, _, doc)) = &self.selected else { return; };
        if doc.kind != "motion" || self.busy || self.fenced || self.has_unsaved() { return; }
        let Some((tb, last)) = doc.controls.motion_clock else { return; };
        if tb != 1000 || u64::from(tick) > last { return; }
        // Replacing the preview drops its playback session. Scrubbing pauses
        // playback and restores a saved frame at the exact document time.
        let field = self.visual.as_ref().and_then(|f| f.time_input.clone())
            .unwrap_or_else(|| cx.new(|cx| InputState::new(window, cx).validate(|s, _| s.len() <= 24)));
        field.update(cx, |i, cx| i.set_value((f64::from(tick) / 1000.).to_string(), window, cx));
        self.show_surface(package, Target::Tick(u64::from(tick)), Some(field), cx);
    }
    pub(super) fn focus_visual_canvas(
        &self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if let Some(frame) = &self.visual {
            frame.focus.focus(window, cx);
        }
    }
    fn visual_cleanup_pending(&self) -> bool {
        self.visual_jobs.load(Ordering::Acquire) != 0
            || self.audio_in_use.load(Ordering::Acquire)
            || crate::work_pdf_render::artboard_browsers_running()
    }
}
impl OrdinaryStartupView {
    pub(in crate::ordinary_startup_view) fn finish_visual_preview(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.work.visual = None;
        if let Some(panel)=&mut self.work.objects{panel.stop_media_inspection();}
        if !self.work.visual_cleanup_pending() {
            return true;
        }
        self.status = "Closing the Work preview.".into();
        if !self.work.waiting_for_visual_close {
            self.work.waiting_for_visual_close = true;
            cx.spawn_in(window, async move |view, cx| {
                let start = std::time::Instant::now();
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(60))
                        .await;
                    let pending = view.update_in(cx, |v, w, cx| {
                        if v.work.visual_cleanup_pending() {
                            if start.elapsed().as_secs() < 50 {
                                return true;
                            }
                            v.work.waiting_for_visual_close = false;
                            v.status =
                                "The Work preview is still closing. Try closing the window again."
                                    .into();
                        } else {
                            v.work.waiting_for_visual_close = false;
                            if v.allow_native_close(w, cx) {
                                w.remove_window();
                            }
                        }
                        cx.notify();
                        false
                    });
                    if !matches!(pending, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        cx.notify();
        false
    }
}
impl WorkBrowse {
    pub(super) fn preview_tick(&self)->Option<u32>{
        let frame=self.visual.as_ref()?;
        let (item,revision,doc)=self.selected.as_ref()?;
        if *item!=frame.item || *revision!=frame.revision || !frame.target.matches(doc){return None;}
        match frame.target{Target::Tick(tick)=>frame.shown_tick.unwrap_or(tick).try_into().ok(),_=>None}
    }
    pub(super) fn visual_controls(
        &self,
        mut row: Div,
        doc: &WorkDocumentRead,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let Some(target) = Target::for_document(doc) else {
            return row;
        };
        let Some((item, rev, _)) = &self.selected else {
            return row;
        };
        let frame = self
            .visual
            .as_ref()
            .filter(|f| f.item == *item && f.revision == *rev && f.target.matches(doc));
        let open = frame.is_some();
        let timed = matches!(target, Target::Tick(_));
        if doc.kind == "image" {
            if let Target::Surface { id, .. } = &target {
                let original = frame.is_some_and(|f| {
                    matches!(
                        f.target,
                        Target::Surface {
                            original_images: true,
                            ..
                        }
                    )
                });
                let comparison = Target::Surface {
                    id: id.clone(),
                    original_images: !original,
                };
                row = row.child(
                    Button::new("work.visual.compare")
                        .label(if original {
                            "Show edited"
                        } else {
                            "Compare original"
                        })
                        .on_activate(
                            self.busy || self.fenced || self.has_unsaved(),
                            cx.listener(move |v, _, _, cx| {
                                v.work.show_surface(
                                    v.saved.inputs.work_package(),
                                    comparison.clone(),
                                    None,
                                    cx,
                                );
                            }),
                        ),
                );
            }
        }
        row = row.child(
            Button::new("work.visual.toggle")
                .label(if open {
                    "Close visual preview"
                } else if timed {
                    "View timeline frame"
                } else {
                    "View canvas"
                })
                .on_activate(
                    !open && (self.busy || self.fenced || self.has_unsaved()),
                    cx.listener(move |v, _, window, cx| {
                        if open {
                            v.work.visual = None;
                            cx.notify();
                        } else {
                            let field = timed.then(|| {
                                let i = cx.new(|cx| {
                                    InputState::new(window, cx).validate(|s, _| s.len() <= 24)
                                });
                                i.update(cx, |f, cx| f.set_value("0", window, cx));
                                i
                            });
                            v.work.show_surface(
                                v.saved.inputs.work_package(),
                                target.clone(),
                                field,
                                cx,
                            );
                        }
                    }),
                ),
        );
        if let Some(frame) = frame {
            let mut label = format!("{} · saved canvas, revision {}", doc.title, rev);
            if matches!(
                frame.target,
                Target::Surface {
                    original_images: true,
                    ..
                }
            ) {
                label = format!(
                    "{} · original image comparison, revision {}",
                    doc.title, rev
                );
            }
            if let (Target::Tick(tick), Some(field), Some((tb, last))) = (
                &frame.target,
                &frame.time_input,
                doc.controls.preview_clock(),
            ) {
                label = format!(
                    "{} · saved frame at {:.3} seconds, revision {}",
                    doc.title,
                    frame.shown_tick.unwrap_or(*tick) as f64 / tb as f64,
                    rev
                );
                let busy = self.busy
                    || self.fenced
                    || self.has_unsaved()
                    || frame.image.is_none() && frame.message.is_none();
                if frame
                    .playing
                    .as_ref()
                    .is_some_and(|s| s.preparing.load(Ordering::Acquire))
                {
                    row = row.child(
                        div()
                            .id("work.video.preparing")
                            .role(Role::Status)
                            .child("Preparing video playback…"),
                    );
                }
                let video = doc.controls.timeline.is_some();
                if let Some(transport) = Playback::read(doc, *tick, tb, last) {
                    let start = transport.start;
                    let playing = frame.playing.is_some();
                    row = row
                        .child(
                            Button::new(if video {
                                "work.video.play"
                            } else {
                                "work.motion.play"
                            })
                            .label(match (video, playing) {
                                (true, true) => "Pause video preview",
                                (true, false) => "Play video preview",
                                (false, true) => "Pause motion preview",
                                (false, false) => "Play motion preview",
                            })
                            .on_activate(
                                busy && !playing,
                                cx.listener(move |v, _, window, cx| {
                                    if playing {
                                        if let Some(p) = &mut v.work.visual {
                                            p.stop_playback();
                                        }
                                        cx.notify();
                                    } else {
                                        v.play_saved_timeline(transport, window, cx);
                                    }
                                }),
                            ),
                        )
                        .child(
                            Button::new(if video {
                                "work.video.restart"
                            } else {
                                "work.motion.restart"
                            })
                            .label(if video {
                                "Restart video preview"
                            } else {
                                "Restart motion preview"
                            })
                            .on_activate(
                                self.busy || self.fenced || self.has_unsaved(),
                                cx.listener(move |v, _, window, cx| {
                                    if let Some(field) =
                                        v.work.visual.as_ref().and_then(|p| p.time_input.clone())
                                    {
                                        field.update(cx, |s, cx| {
                                            s.set_value(
                                                (start as f64 / tb as f64).to_string(),
                                                window,
                                                cx,
                                            )
                                        });
                                        v.work.show_surface(
                                            v.saved.inputs.work_package(),
                                            Target::Tick(start),
                                            Some(field),
                                            cx,
                                        );
                                    }
                                }),
                            ),
                        );
                }
                row = row
                    .child(
                        Input::new(field)
                            .aria_label("Preview playhead in seconds")
                            .disabled(busy || frame.playing.is_some()),
                    )
                    .child(
                        Button::new("work.visual.seek")
                            .label("View frame at playhead")
                            .on_activate(
                                busy || frame.playing.is_some(),
                                cx.listener(move |view, _, window, cx| {
                                    let Some(input) = view
                                        .work
                                        .visual
                                        .as_ref()
                                        .and_then(|p| p.time_input.as_ref())
                                        .cloned()
                                    else {
                                        return;
                                    };
                                    if input.update(cx, |i, cx| {
                                        i.marked_text_range(window, cx).is_some()
                                    }) {
                                        return;
                                    }
                                    let secs = input.read(cx).value().trim().parse::<f64>().ok();
                                    let Some(t) = secs
                                        .filter(|v| v.is_finite() && *v >= 0.)
                                        .map(|f| (f * tb as f64).round())
                                        .filter(|v| *v <= last as f64)
                                    else {
                                        view.work.notice = Some(format!(
                                            "Enter a time from 0 to {:.6} seconds.",
                                            last as f64 / tb as f64
                                        ));
                                        cx.notify();
                                        return;
                                    };
                                    view.work.show_surface(
                                        view.saved.inputs.work_package(),
                                        Target::Tick(t as u64),
                                        Some(input),
                                        cx,
                                    );
                                }),
                            ),
                    );
            }
            if let Some(image) = frame
                .gesture
                .as_ref()
                .and_then(|g| g.image.as_ref())
                .or(frame.image.as_ref())
            {
                let picture = img(image.read(cx).clone()).object_fit(ObjectFit::Contain);
                let mut surface = div()
                    .id("work.visual.image")
                    .role(Role::Group)
                    .aria_label(label)
                    .w_full()
                    .max_w(px(960.));
                if let Some(board) = doc.controls.canvas() {
                    let mut controls = div().flex().flex_wrap().gap_2();
                    let fit = (680. / board.width).min(480. / board.height).clamp(0.1, 1.);
                    for (index, (name, scale)) in [
                        ("10%", 0.1),
                        ("25%", 0.25),
                        ("50%", 0.5),
                        ("75%", 0.75),
                        ("100%", 1.),
                        ("150%", 1.5),
                        ("200%", 2.),
                        ("Fit", fit),
                    ]
                    .into_iter()
                    .enumerate()
                    {
                        controls = controls.child(
                            Button::new(("work.canvas.zoom", index))
                                .label(format!("Canvas zoom {name}"))
                                .on_activate(
                                    frame.zoom == scale,
                                    cx.listener(move |v, _, _, cx| {
                                        if let Some(frame) = &mut v.work.visual {
                                            frame.zoom = scale;
                                            cx.notify();
                                        }
                                    }),
                                ),
                        );
                    }
                    controls = controls.child(
                        Button::new("work.canvas.guides")
                            .label(if frame.guides {
                                "Hide safe guides"
                            } else {
                                "Show safe guides"
                            })
                            .on_activate(
                                false,
                                cx.listener(|v, _, _, cx| {
                                    if let Some(frame) = &mut v.work.visual {
                                        frame.guides = !frame.guides;
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
                    controls = controls.child(
                        Button::new("work.canvas.snap")
                            .label(if frame.snap {
                                "Disable 8 px snap"
                            } else {
                                "Enable 8 px snap"
                            })
                            .on_activate(
                                false,
                                cx.listener(|view, _, _, cx| {
                                    if let Some(f) = &mut view.work.visual {
                                        f.snap = !f.snap;
                                        cx.notify();
                                    }
                                }),
                            ),
                    );
                    row = row.child(controls);
                    if doc.controls.boards.is_some() && matches!(frame.target, Target::Surface { original_images: false, .. }) {
                        let selected = self.objects.as_ref()
                            .map(|panel| panel.selected_layer_ids(item, *rev, &board.active))
                            .unwrap_or_default();
                        let hint = board_input::keyboard_hint(&board.hit_layers, &selected);
                        row = row.child(div().id("work.canvas.keyboard-size")
                            .role(Role::Status).aria_label(hint.clone()).text_sm().child(hint));
                    }
                } else if doc.controls.animation.is_some() {
                    let (zoom_out, zoom_in) = motion_zoom_steps(frame.zoom);
                    let mut controls = div().flex().gap_2();
                    for (id, label, scale) in [
                        (
                            "work.motion.zoom.out",
                            "Decrease motion zoom",
                            zoom_out,
                        ),
                        (
                            "work.motion.zoom.in",
                            "Increase motion zoom",
                            zoom_in,
                        ),
                    ] {
                        let scale = scale as f64 / 10.;
                        controls = controls.child(Button::new(id).label(label).on_activate(
                            frame.zoom == scale
                                || (id == "work.motion.zoom.out" && frame.zoom <= 0.1),
                            cx.listener(move |v, _, _, cx| {
                                if let Some(frame) = &mut v.work.visual {
                                    frame.zoom = scale;
                                    cx.notify();
                                }
                            }),
                        ));
                    }
                    row = row.child(controls);
                }
                let dimensions = doc.controls.canvas()
                    .map(|b| (b.width, b.height, b.guide_inset, if doc.kind == "slides" { "Slide canvas" } else { "Artboard" }))
                    .or_else(|| {
                        doc.controls
                            .animation
                            .as_ref()
                            .map(|a| (a.width, a.height, 24., "Motion canvas"))
                    });
                let mut inline_editor = false;
                if let Some((width, height, guide_inset, title)) = dimensions {
                    let mut board_view = div()
                        .id("work.canvas.board")
                        .role(Role::Group)
                        .aria_label(format!("{title} at {:.0}% zoom", frame.zoom * 100.))
                        .relative()
                        .flex_shrink_0()
                        .w(px((width * frame.zoom) as f32))
                        .h(px((height * frame.zoom) as f32));
                    if doc.controls.canvas()
                        .is_some_and(|b| b.background == "transparent")
                    {
                        board_view = board_view.child(board_input::checkerboard());
                    }
                    board_view = board_view.child(picture.size_full());
                    if frame.guides && width.min(height) > 2. * guide_inset {
                        let inset = px((guide_inset * frame.zoom) as f32);
                        board_view = board_view.child(
                            div()
                                .absolute()
                                .top(inset)
                                .left(inset)
                                .right(inset)
                                .bottom(inset)
                                .border(px(frame.zoom as f32))
                                .border_dashed()
                                .border_color(rgba(0x7080a066)),
                        );
                    }
                    if let Some(boards) = doc.controls.canvas() {
                        board_view = board_input::interactive(board_view, self, frame, boards, cx);
                        if let Some(field) = self.canvas_text_input(boards, frame.zoom, cx) {
                            board_view = board_view.child(field);
                            inline_editor = true;
                        }
                    } else if doc.controls.animation.is_some() && frame.playing.is_none()
                        && !frame.rendering && !self.busy && !self.fenced && !self.has_unsaved()
                    {
                        if let (Some(panel), Target::Tick(t)) = (&self.objects, &frame.target) {
                            if let Ok(tick) = u32::try_from(frame.shown_tick.unwrap_or(*t)) {
                                board_view = panel.motion_input(
                                    board_view, doc, tick, frame.zoom, frame.focus.clone(), frame.active.clone(), cx,
                                );
                            }
                        }
                    }
                    surface = surface
                        .max_h(px(480.))
                        .min_w_0()
                        .overflow_scroll()
                        .child(board_view);
                } else {
                    let mut stage = div().id("work.video.stage").relative().w_full().h(px(440.))
                        .child(picture.size_full());
                    if frame.playing.is_none() && !frame.rendering && !self.busy && !self.fenced && !self.has_unsaved() {
                        if let (Some(panel), Some(tick)) = (&self.objects, frame.shown_tick) {
                            if let Ok(tick) = u32::try_from(tick) {
                                stage = panel.video_input(stage, doc, tick, frame.focus.clone(), frame.active.clone(), cx);
                            }
                        }
                    }
                    surface = surface.child(stage);
                }
                row = row.child(surface);
                if self.canvas_text_open() {
                    row = row.child(self.edit_panel_with_input(!inline_editor, cx));
                }
            } else {
                let msg = frame
                    .message
                    .as_deref()
                    .unwrap_or("Rendering saved canvas…")
                    .to_owned();
                row = row.child(
                    div()
                        .id("work.visual.status")
                        .role(Role::Status)
                        .aria_label(msg.clone())
                        .child(msg),
                );
            }
        }
        row
    }
    pub(super) fn refresh_edited_canvas(
        &mut self,
        package: WorkPackage,
        ids: &[String],
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        let Some((item, rev, doc)) = &self.selected else {
            return;
        };
        // Inspector-only edits also advance the saved revision. Keep those
        // layers selected without opening a preview the user did not request.
        if let Some(panel) = &mut self.objects {
            panel.restore_canvas_selection(item, *rev, doc, ids);
        }
        let Some(old) = self.visual.as_ref() else {
            return;
        };
        if old.item != *item
            || old.revision.checked_add(1) != Some(*rev)
            || !old.target.matches(doc)
        {
            return;
        }
        let target = old.target.clone();
        self.show_surface(package, target, None, cx);
    }
    pub(super) fn refresh_edited_frame(&mut self, package: WorkPackage, cx: &mut Context<OrdinaryStartupView>) {
        let Some((item, rev, doc)) = &self.selected else { return; };
        let Some(old) = &self.visual else { return; };
        let Target::Tick(tick) = &old.target else { return; };
        if old.item != *item || old.revision.checked_add(1) != Some(*rev) { return; }
        let video = doc.kind == "video";
        let Some((_, last)) = doc.controls.preview_clock() else {
            if video { self.visual = None; }
            return;
        };
        let at = old.shown_tick.unwrap_or(*tick);
        if video {
            // Deleting or ripple-trimming the tail can remove the displayed frame.
            // Preserve the edit boundary, but request a frame inside the new range.
            let target = at.min(last);
            let field = if target == *tick { old.time_input.clone() } else { None };
            self.show_surface(package, Target::Tick(target), field, cx);
        } else if at <= last {
            self.show_surface(package, Target::Tick(at), old.time_input.clone(), cx);
        }
    }
    // The save completes outside a window update. Create the clamped time
    // field once on the next render, without disturbing an existing draft.
    pub(super) fn sync_video_preview_time(&mut self, window: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
        let (Some(frame), Some((item, revision, doc))) = (&mut self.visual, &self.selected) else { return; };
        if frame.time_input.is_some() || doc.kind != "video" || frame.item != *item
            || frame.revision != *revision || !frame.target.matches(doc) { return; }
        let Target::Tick(tick) = &frame.target else { return; };
        let seconds = (*tick as f64 / doc.controls.timebase as f64).to_string();
        frame.time_input = Some(cx.new(|cx| InputState::new(window, cx)
            .validate(|s, _| s.len() <= 24).default_value(seconds)));
    }
    fn show_surface(
        &mut self,
        package: WorkPackage,
        target: Target,
        time_input: Option<Entity<InputState>>,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        self.show_surface_with_reader(package, target, time_input, None, cx);
    }

    fn show_surface_with_reader(
        &mut self,
        package: WorkPackage,
        target: Target,
        time_input: Option<Entity<InputState>>,
        reader: Option<SharedVideoReader>,
        cx: &mut Context<OrdinaryStartupView>,
    ) {
        if self.busy || self.has_unsaved() || self.fenced {
            return;
        }
        let Some((item, rev, doc)) = &self.selected else {
            return;
        };
        if !target.matches(doc) {
            return;
        }
        let active = Arc::new(AtomicBool::new(true));
        let serial = active.clone();
        let prior = self.visual.as_ref().filter(|f| f.item == *item);
        let zoom = prior.map(|f| f.zoom).unwrap_or_else(|| {
            doc.controls
                .animation
                .as_ref()
                .map_or(0.5, |a| (640. / a.width).min(400. / a.height).min(1.))
        });
        let guides = prior.is_none_or(|f| f.guides);
        let focus = prior
            .map(|p| p.focus.clone())
            .unwrap_or_else(|| cx.focus_handle());
        let snap = prior.is_none_or(|p| p.snap);
        self.visual = Some(Preview {
            focus,
            snap,
            gesture: None,
            item: item.clone(),
            revision: *rev,
            target: target.clone(),
            time_input,
            active: active.clone(),
            image: None,
            shown_tick: None,
            rendering: true,
            playing: None,
            zoom,
            guides,
            message: None,
        });
        let (item, rev) = (item.clone(), *rev);
        let proxy = self.objects.as_ref().and_then(|p| p.video_proxy(&item, rev));
        let owner = self.owner.clone();
        let renderer = cx.svg_renderer();
        let pending = VisualJob::begin(self);
        let job = cx.background_executor().spawn(async move {
            let _pending = pending;
            let current = || active.load(Ordering::Acquire);
            let bytes = if let (Some(reader), Target::Tick(tick)) = (reader, &target) {
                let mut reader = try_preview_lock(&reader)?;
                if !current() || !reader.matches(&item, rev) {
                    return Err(WorkSaveError::Rejected);
                }
                let bytes=reader.frame(*tick).map_err(|_|WorkSaveError::Compatibility)?;
                if std::env::var_os("MUSEBENCH_WORK_VIDEO_DIAGNOSTIC").is_some_and(|value| value=="1") {
                    eprintln!("work-video: decoded saved revision {rev} tick {tick}");
                }
                bytes
            } else {
                let guard = try_preview_lock(&owner)?;
                let library = guard.as_ref().ok_or(WorkSaveError::Rejected)?;
                match target {
                    Target::Surface {
                        id: surface,
                        original_images,
                    } => library.preview_saved_scene(
                        &package,
                        &item,
                        rev,
                        &surface,
                        current,
                        |saved, id| {
                            crate::work_document_export::scene_preview(
                                saved,
                                id,
                                original_images,
                                &current,
                            )
                            .map_err(|_| WorkSaveError::Compatibility)
                        },
                    ),
                    Target::Tick(t) => library.preview_saved_frame_files(
                        &package,
                        &item,
                        rev,
                        t,
                        current,
                        true,
                        |saved, files, tick| {
                            let result = if saved.document["kind"] == "video" {
                                crate::work_document_export::video_playback::preview_movies(
                                    saved, files, tick, &current, proxy,
                                )
                            } else {
                                crate::work_document_export::frame_preview(saved, tick, &current)
                            };
                            result.map_err(|_| WorkSaveError::Compatibility)
                        },
                    ),
                }?
            };
            if !current() {
                return Err(WorkSaveError::Rejected);
            }
            Image::from_bytes(ImageFormat::Png, bytes)
                .to_image_data(renderer)
                .map_err(|_| WorkSaveError::Compatibility)
        });
        cx.spawn(async move|this,cx|{
            let result=job.await;let _=this.update(cx,|v,cx|{
                let Some(panel)=v.work.visual.as_mut().filter(|p|Arc::ptr_eq(&p.active,&serial))else{return;};
                panel.rendering=false;
                match result{
                    Ok(image)=>{
                        if let Target::Tick(t)=panel.target{panel.shown_tick=Some(t);}
                        // Playback frames are transient. Release the GPU texture as
                        // soon as the last preview referencing this frame goes away.
                        panel.image=Some(cx.new(|cx: &mut Context<Arc<RenderImage>>| {
                            cx.on_release(|image,cx|cx.drop_image(image.clone(),None)).detach();
                            image
                        }));
                    }
                    Err(_)=>{
                        panel.image=None;
                        panel.stop_playback();
                        panel.message=Some("The saved scene could not be rendered. Reopen the item to refresh its saved content.".into());
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }
}

#[derive(Clone, Copy)]
struct Playback {
    start: u64,
    end: u64,
    last_frame: u64,
    timebase: u64,
    fps: f64,
    video_rate: Option<(u32, u32)>,
    looping: bool,
    video: bool,
}
impl Playback {
    fn read(doc: &WorkDocumentRead, tick: u64, timebase: u64, last_frame: u64) -> Option<Self> {
        if let Some(animation) = &doc.controls.animation {
            let (start, end) =
                doc.controls
                    .motion_scene_ranges
                    .iter()
                    .copied()
                    .find(|&(a, b)| {
                        b > a && tick >= a && (tick < b || tick == last_frame && b == last_frame)
                    })?;
            Some(Self {
                start,
                end,
                last_frame: end,
                timebase,
                fps: f64::from(animation.fps.clamp(1, 60)),
                video_rate: None,
                looping: animation.looping,
                video: false,
            })
        } else {
            let fps = doc.controls.video_frame_rate()?;
            let rate = doc.controls.timeline.as_ref()?.frame_rate;
            if !fps.is_finite() || fps <= 0. || timebase == 0 || rate.0 == 0 || rate.1 == 0 {
                return None;
            }
            Some(Self {
                start: 0,
                end: last_frame.checked_add(1)?,
                last_frame,
                timebase,
                fps,
                video_rate: Some(rate),
                looping: false,
                video: true,
            })
        }
    }
    fn tick(self, initial: u64, elapsed: std::time::Duration) -> (u64, bool) {
        let relative = if let Some((num, den)) = self.video_rate {
            // Keep playback and the timeline cache on the same absolute frame
            // grid at fractional frame rates. A seek can fall between frames,
            // and its first sample must never predate the held source range.
            const NS: u128 = 1_000_000_000;
            let tb = u128::from(self.timebase);
            let unit = tb * u128::from(den);
            let num = u128::from(num);
            let first = u128::from(initial.saturating_sub(self.start));
            let stop = u128::from(self.end - self.start);
            let position = first * NS + elapsed.as_nanos().min((stop * NS).div_ceil(tb)) * tb;
            let frame = (position * num + unit * NS / 2) / (unit * NS);
            let rounded = (frame * unit + num / 2) / num;
            if position >= stop * NS { stop as u64 } else { rounded.max(first).min(stop - 1) as u64 }
        } else {
            let relative = initial.saturating_sub(self.start) as f64
                + elapsed.as_secs_f64() * self.timebase as f64;
            relative.floor() as u64
        };
        let duration = self.end - self.start;
        let finished = !self.looping && relative >= duration;
        let tick = if self.looping {
            self.start + relative % duration
        } else {
            (self.start + relative.min(duration)).min(self.last_frame)
        };
        (tick, finished)
    }
}
impl OrdinaryStartupView {
    pub(super) fn play_cached_video(
        &mut self, first: u64, until: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.work.busy || self.work.fenced || self.work.has_unsaved() { return; }
        let Some((item, revision, doc)) = &self.work.selected else { return; };
        let Some(cache) = self.work.objects.as_ref().and_then(|p| p.video_proxy(item, *revision))
            .and_then(|weak| weak.upgrade()) else { return; };
        if !cache.enabled() || cache.span() != (first, until) || doc.controls.timeline.is_none() {
            return;
        }
        self.play_video_interval(first, until, window, cx);
    }

    pub(super) fn play_video_interval(
        &mut self, first: u64, until: u64, window: &mut Window, cx: &mut Context<Self>,
    ) {
        if self.work.busy || self.work.fenced || self.work.has_unsaved() { return; }
        let Some((item, revision, doc)) = &self.work.selected else { return; };
        if doc.controls.timeline.is_none() || until > doc.controls.video_extent_ticks()
            || until <= first.saturating_add(1) || until - first > doc.controls.timebase.saturating_mul(7200)
        { return; }
        let Some(panel) = self.work.visual.as_ref() else { return; };
        if panel.item != *item || panel.revision != *revision || panel.playing.is_some()
            || !matches!(panel.target, Target::Tick(t) if t == first)
        { return; }
        if let Some(transport) = Playback::read(doc, first, doc.controls.timebase, until - 1) {
            self.play_saved_timeline(transport, window, cx);
        }
    }

    pub(super) fn toggle_video_transport(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.work.busy || self.work.fenced || self.work.has_unsaved() { return; }
        let Some((item, revision, doc)) = &self.work.selected else { return; };
        let Some(frame) = self.work.visual.as_mut().filter(|p| p.item == *item && p.revision == *revision && p.target.matches(doc)) else {
            self.work.notice = Some("Open a timeline frame first to use playback shortcuts.".into());
            cx.notify();
            return;
        };
        if frame.playing.is_some() {
            frame.stop_playback();
            cx.notify();
            return;
        }
        let Target::Tick(tick) = frame.target else { return; };
        if frame.image.is_none() || frame.rendering || doc.controls.timeline.is_none() { return; }
        let Some((tb, last)) = doc.controls.preview_clock() else { return; };
        if let Some(clock) = Playback::read(doc, tick, tb, last) {
            self.play_saved_timeline(clock, window, cx);
        }
    }
    fn play_saved_timeline(
        &mut self,
        transport: Playback,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session_lifetime = VisualJob::begin(&self.work);
        let Some(panel) = self.work.visual.as_mut() else {
            return;
        };
        let Target::Tick(initial) = panel.target else {
            return;
        };
        let initial = if transport.video && initial >= transport.last_frame {
            transport.start
        } else {
            initial
        };
        let session = Arc::new(PlaybackSession::new(transport.video));
        panel.playing = Some(session.clone());
        let output_in_use = self.work.audio_in_use.clone();
        let current_session = session.clone();
        let prepare = transport.video.then(|| {
            let owner = self.work.owner.clone();
            let item = panel.item.clone();
            let revision = panel.revision;
            let proxy = self.work.objects.as_ref().and_then(|p| p.video_proxy(&item, revision));
            let active = current_session.active.clone();
            cx.background_executor().spawn(async move {
                let current = || active.load(Ordering::Acquire);
                if !current() {
                    return Err("Video playback cancelled.".to_owned());
                }
                let guard = try_preview_lock(&owner).map_err(|_| "The video library is busy. Try playback again.")?;
                let library = guard.as_ref().ok_or("The video library is closed.")?;
                // Preserve the decoder error while the library independently validates the saved revision.
                let audio = library
                    .prepare_video_range_files(
                        &item,
                        revision,
                        initial,
                        transport.end,
                        true,
                        current,
                        |saved, files, start, end| {
                            Ok(PreparedAudio::from_movies(saved, files, start, end, &current))
                        },
                    )
                    .map_err(|_| "The selected video or its managed audio changed.".to_owned())??;
                let frames = library.prepare_video_range_files(
                    &item,
                    revision,
                    initial,
                    transport.end,
                    false,
                    current,
                    |saved, files, start, end| Ok(PreparedFrames::from_movies(saved, files, start, end, &current)),
                );
                drop(guard);
                if !current() {
                    return Err("Video playback cancelled.".into());
                }
                // A long timeline can exceed the combined source limit even though each frame fits.
                // The existing frame reader validates each requested frame in that case.
                let frames = match frames {
                    Ok(Ok(prepared)) if prepared.matches(&item, revision) => Some(Arc::new(
                        std::sync::Mutex::new(prepared.using_proxy(proxy).start(active.clone())?),
                    )),
                    Ok(Ok(_)) => {
                        return Err("The prepared video belongs to another revision.".into());
                    }
                    _ => None,
                };
                Ok((audio, frames))
            })
        });
        let timer = std::time::Duration::from_secs_f64(1. / transport.fps.clamp(1., 60.));
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let _session_lifetime = session_lifetime;
            let mut reader = None;
            let sound = if let Some(prepare) = prepare {
                let prepared = prepare.await.map(|(audio, frames)| {
                    reader = frames;
                    audio
                });
                // A quick pause/resume keeps the new request pending until the old output releases its device.
                if prepared.as_ref().is_ok_and(|audio| audio.has_audio()) {
                    while output_in_use.load(Ordering::Acquire) {
                        if !session.active.load(Ordering::Acquire) {
                            return;
                        }
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(10))
                            .await;
                    }
                }
                let result = this.update_in(cx, |v, _, cx| {
                    let work = &mut v.work;
                    let Some(panel) = work.visual.as_mut() else {
                        return None;
                    };
                    if !panel
                        .playing
                        .as_ref()
                        .is_some_and(|s| Arc::ptr_eq(s, &session))
                    {
                        return None;
                    }
                    if !matches!(v.section, Section::Work)
                        || work.busy
                        || work.fenced
                        || !work
                            .selected
                            .as_ref()
                            .is_some_and(|(id, rev, _)| id == &panel.item && *rev == panel.revision)
                    {
                        panel.stop_playback();
                        cx.notify();
                        return None;
                    }
                    session.preparing.store(false, Ordering::Release);
                    let started = prepared.and_then(|audio| {
                        if !audio.matches(&panel.item, panel.revision) {
                            return Err(
                                "The prepared audio belongs to a different saved revision.".into(),
                            );
                        }
                        if audio.has_audio() {
                            audio.play(session.active.clone()).map(Some)
                        } else {
                            Ok(None)
                        }
                    });
                    cx.notify();
                    match started {
                        Ok(output) => {
                            if output.is_some() {
                                output_in_use.store(true, Ordering::Release);
                            }
                            Some(output)
                        }
                        Err(e) => {
                            panel.stop_playback();
                            work.notice = Some(format!("Video playback unavailable: {e}"));
                            None
                        }
                    }
                });
                match result {
                    Ok(Some(output)) => output,
                    _ => return,
                }
            } else {
                None
            };
            let started = std::time::Instant::now();
            loop {
                cx.background_executor().timer(timer).await;
                let keep = this.update_in(cx, |v, window, cx| {
                    let w = &mut v.work;
                    let unavailable = !matches!(v.section, Section::Work)
                        || w.busy
                        || w.fenced
                        || w.has_unsaved();
                    let Some(panel) = w.visual.as_mut() else {
                        return false;
                    };
                    if !panel
                        .playing
                        .as_ref()
                        .is_some_and(|s| Arc::ptr_eq(s, &session))
                    {
                        return false;
                    }
                    if unavailable
                        || !w
                            .selected
                            .as_ref()
                            .is_some_and(|(id, rev, _)| *id == panel.item && *rev == panel.revision)
                    {
                        panel.stop_playback();
                        cx.notify();
                        return false;
                    }
                    if panel.rendering {
                        return true;
                    }
                    let (tick, finished) = if let Some(audio) = &sound {
                        match audio.status() {
                            PlaybackStatus::Starting => return true,
                            PlaybackStatus::Playing => {
                                let elapsed = audio.position_tick().saturating_sub(initial) as f64
                                    / transport.timebase as f64;
                                // Keep the last partial video frame on screen until the audio device drains.
                                (
                                    transport
                                        .tick(initial, std::time::Duration::from_secs_f64(elapsed))
                                        .0,
                                    false,
                                )
                            }
                            PlaybackStatus::Completed => (transport.last_frame, true),
                            PlaybackStatus::Stopped => {
                                panel.stop_playback();
                                cx.notify();
                                return false;
                            }
                            PlaybackStatus::Failed(reason)
                            | PlaybackStatus::CleanupUnconfirmed(reason) => {
                                panel.stop_playback();
                                w.notice = Some(format!("Video playback stopped: {reason}"));
                                cx.notify();
                                return false;
                            }
                        }
                    } else {
                        transport.tick(initial, started.elapsed())
                    };
                    if !finished && panel.shown_tick == Some(tick) {
                        return true;
                    }
                    let Some(field) = panel.time_input.clone() else {
                        return false;
                    };
                    // Carry playback through a frame refresh. Other replacements stop it.
                    let owned_session = panel.playing.take();
                    let image = panel.image.clone();
                    let shown = panel.shown_tick;
                    field.update(cx, |s, cx| {
                        s.set_value(
                            (tick as f64 / transport.timebase as f64).to_string(),
                            window,
                            cx,
                        )
                    });
                    w.show_surface_with_reader(
                        v.saved.inputs.work_package(),
                        Target::Tick(tick),
                        Some(field),
                        if finished { None } else { reader.clone() },
                        cx,
                    );
                    if let Some(next) = w.visual.as_mut() {
                        next.image = image;
                        next.shown_tick = shown;
                        if finished {
                            session.cancel();
                        } else {
                            next.playing = owned_session;
                        }
                    }
                    !finished
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
            session.cancel();
            // Start both joins before awaiting either: a stuck decoder must not
            // keep the audio gate closed after the output worker has exited.
            let decoder_cleanup = reader.map(|reader| cx.background_executor().spawn(async move {
                reader.lock().map_err(|_| {
                    "Video decoder cleanup could not be confirmed.".to_string()
                })?.stop()
            }));
            let audio_cleanup = sound.map(|mut output| cx.background_executor().spawn(async move {
                output.stop()
            }));
            if let Some(cleanup) = audio_cleanup {
                let status = cleanup.await;
                // Unknown device cleanup keeps the UI fence closed as well as
                // the device lease; only a confirmed stop permits another use.
                if !matches!(&status, PlaybackStatus::CleanupUnconfirmed(_)) {
                    output_in_use.store(false, Ordering::Release);
                }
                if let PlaybackStatus::CleanupUnconfirmed(reason) = status {
                    let _ = this.update(cx, |v, cx| {
                        v.work.notice = Some(format!(
                            "Audio output cleanup could not be confirmed: {reason}"
                        ));
                        cx.notify();
                    });
                }
            }
            // The session lifetime remains held until decoder cleanup also
            // finishes, so navigation and shutdown retain their existing fence.
            if let Some(cleanup) = decoder_cleanup {
                if let Err(reason) = cleanup.await {
                    let _ = this.update(cx, |v, cx| {
                        v.work.notice = Some(reason);
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }
}

#[cfg(test)]
#[::core::prelude::v1::test]
fn preview_lock_rejects_contention_without_waiting() {
    let mutex = std::sync::Mutex::new(7);
    let held = mutex.lock().unwrap();
    assert!(try_preview_lock(&mutex).is_err());
    drop(held);
    assert_eq!(*try_preview_lock(&mutex).unwrap(), 7);
}
