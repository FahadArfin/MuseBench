// User-facing lifecycle of a single saved export.
use super::*;
use crate::ordinary_code_actor::{OrdinaryRenderUpdate, RenderTicket};
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Step {
    Prepare,
    Status,
    Cancel,
    Output,
    Release,
    ReleaseUnconfirmed,
}

#[derive(Clone, Copy, Default)]
pub(super) enum Format {
    #[default]
    Mp4,
    Gif,
    Pdf,
    ScenePdf,
    ScenePng,
    SceneJpeg,
    SceneWebp,
}
impl Format {
    fn label(self) -> &'static str { match self { Self::Mp4 => "MP4", Self::Gif => "GIF", Self::Pdf | Self::ScenePdf => "PDF", Self::ScenePng => "PNG", Self::SceneJpeg => "JPEG", Self::SceneWebp => "WebP" } }
}

pub(super) struct RenderUi {
    format: Format,
    owner: Option<(String, Revision, u64)>,
    ticket: Option<RenderTicket>,
    step: Step,
    due: Instant,
    cancel_requested: bool,
    cancel_sent: bool,
    message: String,
}

impl Default for RenderUi {
    fn default() -> Self {
        Self {
            format: Format::default(),
            owner: None,
            ticket: None,
            step: Step::Prepare,
            due: Instant::now(),
            cancel_requested: false,
            cancel_sent: false,
            message: String::new(),
        }
    }
}

impl RenderUi {
    pub fn active(&self) -> bool {
        self.owner.is_some()
    }

    pub fn start(&mut self, id: String, library: Revision, revision: u64, format: Format) {
        if self.active() {
            return;
        }
        *self = Self::default();
        self.format = format;
        self.owner = Some((id, library, revision));
        self.message = "Preparing the exporter…".into();
    }

    pub fn poll(&mut self, actor: &OrdinaryCodeActor) -> bool {
        let Some((id, library, revision)) = self.owner.as_ref() else {
            return false;
        };
        if let Some(ticket) = self.ticket.as_ref() {
            let Some(result) = ticket.poll() else {
                return false;
            };
            self.ticket = None;
            self.due = Instant::now();
            match result {
                Ok(OrdinaryRenderUpdate::Preparing) => {
                    self.step = Step::Prepare;
                    self.due += Duration::from_millis(500);
                }
                Ok(OrdinaryRenderUpdate::Active { state, progress }) => {
                    self.message = format!("Export · {state} · {:.0}%", progress * 100.0);
                    self.step =
                        if self.cancel_requested && !self.cancel_sent && state != "cancelling" {
                            Step::Cancel
                        } else {
                            Step::Status
                        };
                    self.due += Duration::from_millis(400);
                }
                Ok(OrdinaryRenderUpdate::CompletedReady) => {
                    self.step = if self.cancel_requested {
                        Step::Release
                    } else {
                        Step::Output
                    };
                    self.message = if self.cancel_requested {
                        "Rendering finished before cancellation. The finished file was not exported."
                    } else {
                        "Saving the finished file…"
                    }
                    .into();
                }
                Ok(OrdinaryRenderUpdate::Published { path, bytes, .. }) => {
                    self.message = format!("{} saved to {path} ({bytes} bytes).", self.format.label());
                    if matches!(self.format, Format::Pdf) { self.message.push_str(" Pagination is estimated; review clipping and table continuation. The editable original is unchanged."); }
                    self.owner = None;
                }
                Ok(OrdinaryRenderUpdate::Unknown) => {
                    self.message = "The export outcome is unknown. Check the profile before attempting another export.".into();
                    self.step = Step::Release;
                }
                Ok(OrdinaryRenderUpdate::Failed) => {
                    self.message = "Export failed.".into();
                    self.step = Step::Release;
                }
                Ok(OrdinaryRenderUpdate::Cancelled) => {
                    self.message = "Export cancelled.".into();
                    self.step = Step::Release;
                }
                Ok(OrdinaryRenderUpdate::Closed { .. }) => {
                    // Closing the transport does not resolve the renderer's last
                    // reported outcome. Keep cancellation, failure or uncertainty visible.
                    self.owner = None;
                }
                Err(_) if self.step == Step::Release => {
                    self.message
                        .push_str(" Closing the export session could not be confirmed.");
                    self.step = Step::ReleaseUnconfirmed;
                }
                Err(_) => {
                    self.message = if self.step == Step::Prepare {
                        "The exporter is unavailable for this selection."
                    } else { "The export outcome could not be confirmed. Check the profile before retrying." }.into();
                    self.step = Step::Release;
                }
            }
            return true;
        }
        if self.step == Step::ReleaseUnconfirmed || Instant::now() < self.due {
            return false;
        }
        if self.cancel_requested && self.step == Step::Prepare {
            self.step = Step::Release;
            self.message = "Export cancelled before rendering started.".into();
        }
        let submit = match self.step {
            Step::Prepare => match self.format {
                Format::Mp4 => actor.render_start(id.clone(), *library, *revision),
                Format::Gif => actor.render_motion_gif_start(id.clone(), *library, *revision),
                Format::Pdf | Format::ScenePdf => actor.render_pdf_start(id.clone(), *library, *revision),
                Format::ScenePng => actor.render_scene_raster_start(id.clone(), *library, *revision, "png"),
                Format::SceneJpeg => actor.render_scene_raster_start(id.clone(), *library, *revision, "jpeg"),
                Format::SceneWebp => actor.render_scene_raster_start(id.clone(), *library, *revision, "webp"),
            },
            Step::Status => actor.render_status(),
            Step::Cancel => {
                self.cancel_sent = true;
                actor.render_cancel()
            }
            Step::Output => actor.render_output(),
            Step::Release => actor.render_close(),
            Step::ReleaseUnconfirmed => return false,
        };
        match submit {
            Ok(ticket) => self.ticket = Some(ticket),
            Err(_) if self.step == Step::Release => {
                self.step = Step::ReleaseUnconfirmed;
                self.message
                    .push_str(" The export session could not close.");
            }
            Err(_) => {
                self.step = Step::Release;
                self.message = "The export request was unavailable.".into();
            }
        }
        true
    }
}

impl OrdinaryCodeView {
    pub(super) fn render_job_controls(
        &self,
        mut panel: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        if !self.media_render.message.is_empty() {
            panel = panel.child(
                div()
                    .id("ordinary.video.render.status")
                    .role(Role::Status)
                    .aria_label(self.media_render.message.clone())
                    .child(self.media_render.message.clone()),
            );
        }
        if self.media_render.active() && !self.actor_stopped {
            if self.media_render.step == Step::ReleaseUnconfirmed {
                panel = panel.child(
                    Button::new("ordinary.video.render.release")
                        .label("Retry closing export session")
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.media_render.step = Step::Release;
                            cx.notify();
                        })),
                );
            } else if matches!(
                self.media_render.step,
                Step::Prepare | Step::Status | Step::Cancel
            ) {
                panel = panel.child(
                    Button::new("ordinary.video.render.cancel")
                        .label("Cancel export")
                        .disabled(self.media_render.cancel_requested)
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.media_render.cancel_requested = true;
                            if this.media_render.ticket.is_none()
                                && this.media_render.step == Step::Status
                            {
                                this.media_render.step = Step::Cancel;
                            }
                            this.media_render.due = Instant::now();
                            this.media_render.message = "Cancelling export…".into();
                            cx.notify();
                        })),
                );
            }
        }
        panel
    }
}
