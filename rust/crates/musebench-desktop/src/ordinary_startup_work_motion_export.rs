use super::*;
#[path = "ordinary_startup_work_video_export.rs"]
mod timeline;
use musebench_core::work::artboard_settings::Options;
use std::sync::atomic::{AtomicBool, Ordering};

const SIZES: [(&str, u32, u32); 3] = [
    ("Landscape GIF", 720, 404),
    ("Portrait GIF", 404, 720),
    ("Square GIF", 720, 720),
];
const VIDEO_SIZES: [(&str, u32, u32); 6] = [
    ("Landscape 720p", 1280, 720),
    ("Landscape 1080p", 1920, 1080),
    ("Portrait 720p", 720, 1280),
    ("Portrait 1080p", 1080, 1920),
    ("Square 720", 720, 720),
    ("Square 1080", 1080, 1080),
];
pub(crate) struct MotionForm {
    video: bool,
    timeline: Option<timeline::Timeline>,
    size: usize,
    fps: u32,
}
impl Default for MotionForm {
    fn default() -> Self {
        Self {
            video: true,
            timeline: None,
            size: 0,
            fps: 30,
        }
    }
}
impl MotionForm {
    pub(crate) fn video(&self) -> bool {
        self.video
    }
    fn sizes(&self) -> &'static [(&'static str, u32, u32)] {
        if self.video { &VIDEO_SIZES } else { &SIZES }
    }
    pub(crate) fn timeline(
        tb: u64,
        end: u64,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Self {
        Self {
            timeline: Some(timeline::Timeline::open(tb, end, window, cx)),
            ..Default::default()
        }
    }
    pub(crate) fn options(
        &self,
        window: &mut Window,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Result<Options, &'static str> {
        let (_, w, h) = self.sizes()[self.size];
        Ok(Options {
            video: self
                .timeline
                .as_ref()
                .map(|t| t.read(window, cx))
                .transpose()?
                .unwrap_or_default(),
            width: Some(w),
            height: Some(h),
            motion_fps: Some(self.fps),
            ..Default::default()
        })
    }
    pub(crate) fn render(
        &self,
        busy: bool,
        motion_clock: Option<(u64, u64)>,
        cx: &mut Context<OrdinaryStartupView>,
    ) -> Div {
        let formats = div().flex().flex_wrap().gap_2().children(
            [(true, "MP4 video"), (false, "Animated GIF")]
                .into_iter()
                .map(|(video, label)| {
                    Button::new(("work.motion.output.format", usize::from(video)))
                        .label(label)
                        .on_activate(
                            busy || video == self.video,
                            cx.listener(move |this, _, _, cx| {
                                if let Some(f) = &mut this.work.motion_export {
                                    f.video = video;
                                    f.size = 0;
                                    f.fps = if video { 30 } else { 15 };
                                    cx.notify();
                                }
                            }),
                        )
                }),
        );
        let mut sizes = div().flex().flex_wrap().gap_2();
        for (i, (label, w, h)) in self.sizes().iter().enumerate() {
            sizes = sizes.child(
                Button::new(("work.motion.output.size", i))
                    .label(format!("{label} ({w} × {h})"))
                    .on_activate(
                        busy || self.size == i,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(f) = &mut this.work.motion_export {
                                f.size = i;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        let mut rates = div().flex().flex_wrap().gap_2();
        let options: &[u32] = if self.timeline.is_some() {
            &[24, 30]
        } else if self.video {
            &[12, 15, 24, 30]
        } else {
            &[12, 15, 24]
        };
        for (i, rate) in options.iter().copied().enumerate() {
            rates = rates.child(
                Button::new(("work.motion.output.fps", i))
                    .label(format!("{rate} fps"))
                    .on_activate(
                        busy || self.fps == rate,
                        cx.listener(move |this, _, _, cx| {
                            if let Some(f) = &mut this.work.motion_export {
                                f.fps = rate;
                                cx.notify();
                            }
                        }),
                    ),
            );
        }
        let (label, w, h) = self.sizes()[self.size];
        let choice = format!("{label}, {w} × {h}, {} fps", self.fps);
        let form = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .id("work.motion.output.selected")
                    .role(Role::Group)
                    .aria_label(choice.clone())
                    .child(choice),
            )
            .children(self.timeline.is_none().then_some(formats))
            .child(sizes)
            .child(rates);
        if !self.video {
            return form.child("GIF supports 256 colors and has no audio.");
        }
        let (form, clock, quality) = if let Some(timeline) = &self.timeline {
            let (clock, quality) = timeline.review(cx);
            (form.child(timeline.render(busy, cx)), clock, Some(quality))
        } else {
            (form, motion_clock, None)
        };
        let estimate = crate::work_document_export::mp4_size_review(w, h, self.fps, clock, quality);
        form.child(div().id("work.motion.output.estimate").role(Role::Label)
            .aria_label(estimate.clone()).child(estimate))
    }
}
impl WorkBrowse {
    pub(crate) fn motion_export_token(&mut self, active: bool) -> Option<Arc<AtomicBool>> {
        let token = active.then(|| Arc::new(AtomicBool::new(true)));
        self.active_motion = token.clone();
        token
    }
    pub(crate) fn cancel_motion(&mut self) {
        if let Some(active) = self.active_motion.as_ref() {
            active.store(false, Ordering::Release);
            self.notice = Some("Stopping media export…".into());
        }
    }
}
