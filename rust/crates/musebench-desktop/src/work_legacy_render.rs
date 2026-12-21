use super::{h264::Encoder, PrivatePrint};
use musebench_core::work::legacy_output::{Format, Render};
use std::time::{Duration, Instant};
pub(crate) fn render(
    job: &Render,
    current: &(impl Fn() -> bool + Sync),
) -> Result<Vec<u8>, String> {
    if !current() {
        return Err("Work export cancelled".into());
    }
    if job.format == Format::Html {
        return Ok(job.html.as_bytes().to_vec());
    }
    let deadline = Instant::now() + Duration::from_secs(300);
    std::thread::scope(|s| {
        let (send, receive) = std::sync::mpsc::sync_channel::<image::RgbaImage>(1);
        let encoder = if job.format == Format::Mp4 {
            let frame_count = job.frames();
            if !(1..=1440).contains(&frame_count) {
                return Err("Motion requires 1 to 1440 frames.".into());
            }
            Some(
                std::thread::Builder::new()
                    .name("Work legacy H.264".into())
                    .spawn_scoped(s, move || {
                        let mut writer = Encoder::new(1280, 720, 12)?;
                        let mut count = 0;
                        for frame in receive {
                            if !current() || Instant::now() >= deadline {
                                return Err("Motion export cancelled".into());
                            }
                            writer.push(&frame)?;
                            count += 1;
                        }
                        if count != frame_count {
                            return Err("Motion frame capture stopped early".into());
                        }
                        writer.finish(deadline, current)
                    })
                    .map_err(|_| "Windows could not start the Work encoder")?,
            )
        } else {
            None
        };
        let renderer = std::thread::Builder::new()
            .name("Work legacy renderer".into())
            .spawn_scoped(s, move || {
                let dir = PrivatePrint::create()?;
                crate::work_pdf_render::render_legacy(&dir.path, job, deadline, current, &|frame| {
                    send.send(frame)
                        .map_err(|_| "Motion encoder stopped".to_owned())
                })
            })
            .map_err(|_| "Windows could not start the Work renderer")?;
        let printed = renderer
            .join()
            .map_err(|_| "Work rendering thread stopped")??;
        if let Some(encoder) = encoder {
            encoder.join().map_err(|_| "Work encoder thread stopped")?
        } else {
            Ok(printed)
        }
    })
}
