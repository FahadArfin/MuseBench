//! Local, silent storyboard preview and H.264 rendering from the bundled artwork.
//! These are stills, not generated footage. Saving is handled by the caller.
use super::*;
use std::time::{Duration, Instant};

const WIDTH: u32 = 320;
// Keep both dimensions macroblock-aligned for the Windows decoder.
const HEIGHT: u32 = 432;
const FPS: u32 = 25;

#[derive(Default)]
pub(super) struct State {
    second: u32,
    pending: bool,
    note: String,
    /// A frozen render; the caller must use the native capability-scoped save flow.
    pub(super) output: Option<Vec<u8>>,
    rendered_shots: Vec<(usize, u32)>,
    saving: bool,
}

fn duration(shots: &[(usize, u32)]) -> u32 {
    shots.iter().map(|(_, seconds)| *seconds).sum()
}

fn shot_at(shots: &[(usize, u32)], second: u32) -> Option<usize> {
    let mut elapsed = 0u32;
    for &(shot, seconds) in shots {
        elapsed = elapsed.checked_add(seconds)?;
        if second < elapsed {
            return Some(shot);
        }
    }
    None
}

fn validate(shots: &[(usize, u32)]) -> Result<(), &'static str> {
    if shots.is_empty()
        || shots.len() > 12
        || shots
            .iter()
            .any(|&(shot, seconds)| shot >= 5 || !matches!(seconds, 5 | 10 | 15))
    {
        return Err("Add at least one valid storyboard shot.");
    }
    Ok(())
}

fn render_mp4(shots: &[(usize, u32)]) -> Result<Vec<u8>, String> {
    validate(shots).map_err(str::to_owned)?;
    let atlas = ::image::load_from_memory(include_bytes!("studio-gallery.png"))
        .map_err(|_| "Could not open the bundled storyboard artwork.")?;
    let cell_w = atlas.width() / 5;
    let cell_h = atlas.height() / 3;
    if cell_w == 0 || cell_h == 0 {
        return Err("Invalid storyboard artwork.".into());
    }
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut encoder = crate::work_document_export::h264::Encoder::new(WIDTH, HEIGHT, FPS)?;
    for &(shot, seconds) in shots {
        let frame = atlas
            .crop_imm(shot as u32 * cell_w, cell_h, cell_w, cell_h)
            .resize_exact(WIDTH, HEIGHT, ::image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        for _ in 0..seconds * FPS {
            if Instant::now() >= deadline {
                return Err("Storyboard rendering timed out.".into());
            }
            encoder.push(&frame)?;
        }
    }
    encoder.finish(deadline, &|| true)
}

/// Render a scrub preview and request a local render. The parent owns save UI.
pub(super) fn render(
    v: &OrdinaryStartupView,
    atlas: &Arc<Image>,
    cx: &mut Context<OrdinaryStartupView>,
) -> Div {
    let shots = &v.studio.shots;
    let total = duration(shots);
    let second = v.studio.video.second.min(total.saturating_sub(1));
    let mut body = div().flex().flex_col().gap_2().mt_3();
    if let Some(shot) = shot_at(shots, second) {
        body = body.child(
            div()
                .relative()
                .w(px(160.))
                .h(px(HEIGHT as f32 / 2.))
                .rounded_lg()
                .overflow_hidden()
                .child(
                    img(atlas.clone())
                        .object_fit(ObjectFit::Fill)
                        .absolute()
                        .w(relative(5.))
                        .h(relative(3.))
                        .left(relative(-(shot as f32)))
                        .top(relative(-1.)),
                ),
        );
    }
    let mut controls = div().flex().flex_wrap().items_center().gap_2();
    for (index, (delta, label)) in [(-1i32, "Previous second"), (1, "Next second")]
        .into_iter()
        .enumerate()
    {
        controls = controls.child(
            Button::new(("studio.video.seek", index))
                .label(label)
                .on_activate(
                    total == 0 || (delta < 0 && second == 0) || (delta > 0 && second + 1 >= total),
                    cx.listener(move |v, _, _, cx| {
                        let total = duration(&v.studio.shots);
                        v.studio.video.second = if delta < 0 {
                            second.saturating_sub(1)
                        } else {
                            second.saturating_add(1).min(total.saturating_sub(1))
                        };
                        cx.notify();
                    }),
                ),
        );
    }
    controls = controls.child(format!(
        "{} / {} seconds",
        if total == 0 { 0 } else { second + 1 },
        total
    ));
    controls = controls.child(
        Button::new("studio.video.render")
            .label(if v.studio.video.pending {
                "Rendering…"
            } else {
                "Render silent MP4"
            })
            .on_activate(
                shots.is_empty() || v.studio.video.pending,
                cx.listener(|v, _, w, cx| {
                    let shots = v.studio.shots.clone();
                    if validate(&shots).is_err() || v.studio.video.pending {
                        return;
                    }
                    v.studio.video.pending = true;
                    v.studio.video.output = None;
                    v.studio.video.note = "Rendering bundled stills locally…".into();
                    let source = shots.clone();
                    let job = cx
                        .background_executor()
                        .spawn(async move { render_mp4(&source) });
                    cx.spawn_in(w, async move |this, cx| {
                        let result = job.await;
                        let _ = this.update(cx, |v, cx| {
                            v.studio.video.pending = false;
                            if v.studio.shots != shots {
                                v.studio.video.note =
                                    "Storyboard changed during rendering; render it again.".into();
                            } else {
                                match result {
                                    Ok(bytes) => {
                                        v.studio.video.output = Some(bytes);
                                        v.studio.video.rendered_shots = shots.clone();
                                        v.studio.video.note =
                                            "MP4 rendered. Choose a destination to save it.".into();
                                    }
                                    Err(error) => v.studio.video.note = error,
                                }
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                    cx.notify();
                }),
            ),
    );
    let can_save = v.studio.video.output.is_some()
        && v.studio.video.rendered_shots == v.studio.shots
        && !v.studio.video.saving
        && !v.studio.video.pending;
    controls = controls.child(
        Button::new("studio.video.save")
            .label("Save MP4…")
            .on_activate(!can_save, cx.listener(|v, _, w, cx| save(v, w, cx))),
    );
    body.child(controls).child(div().text_color(cx.theme().muted_foreground).child("Preview and render use the bundled still images; there is no generated motion or audio."))
        .child(v.studio.video.note.clone())
}

// WorkRecoveryExport already enforces a new destination and a scoped file grant.
enum StudioMp4 {}
impl crate::platform_runtime::chosen::OpenChoice for StudioMp4 {
    type Target = std::fs::File;
    const PURPOSE: musebench_platform::services::FilePurpose =
        musebench_platform::services::FilePurpose::WorkRecoveryExport;
    const OWNER: &'static str = "studio-mp4";
    fn filters() -> Vec<musebench_platform::services::FileFilter> {
        vec![musebench_platform::services::FileFilter {
            name: "MP4 video".into(),
            extensions: vec!["mp4".into()],
        }]
    }
    fn consume(
        runtime: &crate::platform_runtime::PlatformRuntime,
        grant: crate::platform_runtime::FileGrantCapability,
    ) -> Result<
        crate::platform_runtime::Pending<
            Result<Self::Target, musebench_platform::services::PlatformError>,
        >,
        musebench_platform::services::PlatformError,
    > {
        runtime.consume_work_recovery_export(grant)
    }
}

fn save(v: &mut OrdinaryStartupView, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) {
    use crate::platform_runtime::chosen::{Choice, Chooser, OpenChoice};
    use musebench_platform::services::{FilePurpose, PlatformRequest};
    use std::io::{Read, Seek, SeekFrom, Write};
    if v.studio.video.saving
        || v.studio.video.pending
        || v.studio.video.rendered_shots != v.studio.shots
    {
        return;
    }
    let Some(bytes) = v.studio.video.output.clone() else {
        return;
    };
    let shots = v.studio.shots.clone();
    let request = PlatformRequest::PickSave {
        purpose: FilePurpose::WorkRecoveryExport,
        suggested_name: "MuseBench-storyboard.mp4".into(),
        filters: StudioMp4::filters(),
    };
    let Ok(mut chooser) = Chooser::<StudioMp4>::begin(request, w, cx) else {
        v.studio.video.note = "The save dialog could not open.".into();
        cx.notify();
        return;
    };
    v.studio.video.saving = true;
    v.studio.video.note = "Choose a new MP4 filename.".into();
    cx.notify();
    cx.spawn_in(w, async move |this, cx| {
        let mut outcome: Result<(), &str> = Err("Save cancelled.");
        loop {
            let step = this.update_in(cx, |v, w, cx| {
                let current = !v.closing
                    && v.section == Section::Work
                    && v.studio.open
                    && v.studio.mode == 1
                    && v.studio.video.saving
                    && v.studio.shots == shots
                    && v.studio.video.rendered_shots == shots;
                chooser.poll(current, w, cx)
            });
            match step {
                Ok(Choice::Selected(mut file, grant)) => {
                    let payload = bytes.clone();
                    outcome = cx
                        .background_executor()
                        .spawn(async move {
                            let error = "Could not verify the saved MP4.";
                            let result = (|| {
                                if !grant.is_current()
                                    || file.metadata().map_err(|_| error)?.len() != 0
                                {
                                    return Err(error);
                                }
                                for chunk in payload.chunks(64 * 1024) {
                                    if !grant.is_current() {
                                        return Err(error);
                                    }
                                    file.write_all(chunk).map_err(|_| error)?;
                                }
                                file.sync_all().map_err(|_| error)?;
                                file.seek(SeekFrom::Start(0)).map_err(|_| error)?;
                                let mut check = Vec::new();
                                (&mut file)
                                    .take(payload.len() as u64 + 1)
                                    .read_to_end(&mut check)
                                    .map_err(|_| error)?;
                                if check != payload || !grant.is_current() {
                                    return Err(error);
                                }
                                Ok(())
                            })();
                            result?;
                            musebench_platform::windows_services::commit_terminal_output(file)
                                .map_err(|_| error)
                        })
                        .await;
                    chooser.finish();
                }
                Ok(Choice::Closed) | Err(_) => break,
                Ok(Choice::Cancelled) if chooser.failed() => {
                    outcome = Err("The chosen destination could not be opened.")
                }
                Ok(Choice::Pending | Choice::Cancelled) => {}
            }
            cx.background_executor()
                .timer(Duration::from_millis(35))
                .await;
        }
        let _ = this.update(cx, |v, cx| {
            v.studio.video.saving = false;
            v.studio.video.note = match outcome {
                Ok(()) => "Saved and verified the MP4.".into(),
                Err(error) => error.into(),
            };
            cx.notify();
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    #[::core::prelude::v1::test]
    fn timeline_boundaries_follow_playback_order() {
        let shots = [(3, 5), (1, 10), (4, 15)];
        assert_eq!(duration(&shots), 30);
        assert_eq!(shot_at(&shots, 0), Some(3));
        assert_eq!(shot_at(&shots, 4), Some(3));
        assert_eq!(shot_at(&shots, 5), Some(1));
        assert_eq!(shot_at(&shots, 15), Some(4));
        assert_eq!(shot_at(&shots, 30), None);
    }
    #[::core::prelude::v1::test]
    fn encodes_storyboard_with_windows_media_foundation() {
        let output = render_mp4(&[(0, 5)]).expect("Render a short gallery still");
        assert_eq!(output.get(4..8), Some(b"ftyp".as_slice()));
        assert!(output.windows(4).any(|tag| tag == b"mdat"));
    }
    #[::core::prelude::v1::test]
    fn invalid_boards_cannot_render() {
        assert!(validate(&[]).is_err());
        assert!(validate(&[(5, 5)]).is_err());
        assert!(validate(&[(0, 0)]).is_err());
        assert!(validate(&vec![(0, 5); 13]).is_err());
        assert!(validate(&[(0, 5), (1, 10), (4, 15)]).is_ok());
    }
}
