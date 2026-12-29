//! Silent previews from eight Muse Video clips. Decode once off the UI thread.
use super::*;
use std::time::{Duration, Instant};

const WIDTH: u32 = 240;
// Keep both dimensions macroblock-aligned for the Windows decoder.
const HEIGHT: u32 = 320;
const FPS: u32 = 12;

#[derive(Default)]
pub(super) struct State {
    selected: usize,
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

impl State {
    pub(super) fn can_append(&self, count: usize) -> bool {
        count < 12 && !self.pending && !self.saving
    }
    pub(super) fn select(&mut self, i: usize) {
        self.selected = i;
        self.output = None;
        self.note.clear();
    }
}
const CLIPS: [&[u8];8] = [
    include_bytes!("studio/film0.webp"),
    include_bytes!("studio/film1.webp"),
    include_bytes!("studio/film2.webp"),
    include_bytes!("studio/film3.webp"),
    include_bytes!("studio/film4.webp"),
    include_bytes!("studio/film5.webp"),
    include_bytes!("studio/film6.webp"),
    include_bytes!("studio/film7.webp"),
];
fn frames(i: usize) -> Result<Vec<::image::Frame>, String> {
    use ::image::{AnimationDecoder,codecs::webp::WebPDecoder};
    let data = WebPDecoder::new(std::io::Cursor::new(CLIPS[i]))
        .map_err(|_| "Could not read clip")?.into_frames().collect_frames()
        .map_err(|_| "Could not decode clip")?;
    if data.len() != 4 * FPS as usize { return Err("Incomplete video".into()); }
    Ok(data)
}
struct Film;
impl Asset for Film {
    type Source = (usize, bool);
    type Output = Option<Arc<RenderImage>>;
    fn load((i, playing):Self::Source, _: &mut App) -> impl std::future::Future<Output=Self::Output> + Send + 'static {
        async move {
        let mut data = if playing {
            frames(i).ok()?
        } else {
            // Posters decode one frame only. Repeated timeline shots share it.
            use ::image::{AnimationDecoder, codecs::webp::WebPDecoder};
            let decoder = WebPDecoder::new(std::io::Cursor::new(CLIPS[i])).ok()?;
            vec![decoder.into_frames().next()?.ok()?]
        };
        for f in &mut data {
            for pixel in f.buffer_mut().chunks_exact_mut(4) { pixel.swap(0,2); }
        }
        Some(Arc::new(RenderImage::new(data)))
        }
    }
}
pub(super) fn preview(i:usize,playing:bool,w:&mut Window,cx:&mut Context<OrdinaryStartupView>) -> Div {
    let loaded = w.use_asset::<Film>(&(i,playing),cx).flatten();
    div().size_full().children(loaded.map(|image|
        img(image).id(("studio.film",i * 2 + playing as usize)).size_full().object_fit(ObjectFit::Cover)))
}

fn validate(shots: &[(usize, u32)]) -> Result<(), &'static str> {
    if shots.is_empty()
        || shots.len() > 12
        || shots
            .iter()
            .any(|&(shot, seconds)| shot >= CLIPS.len() || !matches!(seconds, 4 | 8 | 12))
    {
        return Err("Add at least one valid storyboard shot.");
    }
    Ok(())
}

fn render_mp4(shots: &[(usize, u32)]) -> Result<Vec<u8>, String> {
    validate(shots).map_err(str::to_owned)?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let mut encoder = crate::work_document_export::h264::Encoder::new(WIDTH, HEIGHT, FPS)?;
    for &(shot, seconds) in shots {
        let frames = frames(shot)?;
        for frame in frames.iter().cycle().take((seconds * FPS) as usize) {
            if Instant::now() >= deadline { return Err("Export timed out.".into()); }
            encoder.push(frame.buffer())?;
        }
    }
    encoder.finish(deadline, &|| true)
}

pub(super) fn render(v: &OrdinaryStartupView, w: &mut Window, cx: &mut Context<OrdinaryStartupView>) -> Div {
    let shots = &v.studio.shots;
    let i = v.studio.video.selected.min(shots.len()-1);
    let (shot, secs) = shots[i];
    let mut body = div().flex().flex_col().gap_1().rounded(px(16.)).p_2().bg(cx.theme().muted);
    let mut controls = div().flex().flex_wrap().items_center().gap_1();
    let mut strip = div().flex().flex_wrap().items_center().gap_1();
    for (n, &(clip, length)) in shots.iter().enumerate() {
        let poster = w.use_asset::<Film>(&(clip,false),cx).flatten();
        let label = format!("Shot {} · {} · {length}s",n+1,CARDS[1][clip].0);
        let border = if n == i { cx.theme().primary } else { cx.theme().border };
        let frame = div().relative().w(px(48.)).h(px(36.)).rounded(px(9.)).overflow_hidden()
            .border_2().border_color(border)
            .children(poster.map(|image| img(image).size_full().object_fit(ObjectFit::Cover)))
            .child(div().absolute().bottom(px(1.)).right(px(1.)).px_1().rounded(px(6.))
                .text_size(px(10.)).bg(rgba(0x0a101ccc)).text_color(rgb(0xffffff)).child(format!("{length}s")));
        strip = strip.child(Button::new(("studio.clip",n)).ghost().rounded(px(9.))
            .w(px(48.)).h(px(36.)).p_0().child(frame)
            .accessibility_label(label.clone()).tooltip(label)
            .on_activate(false,cx.listener(move |v,_,_,cx| {v.studio.video.selected=n;cx.notify();})));
    }
    body = body.child(strip);
    controls = controls.child(div().text_sm().font_weight(FontWeight::MEDIUM).child(CARDS[1][shot].0));
    for (k, (label, hint)) in [(format!("{secs}s"),"Loop duration"),("←".into(),"Earlier"),("→".into(),"Later"),("×".into(),"Remove")].into_iter().enumerate() {
        if shots.len() == 1 && matches!(k,1|2) { continue; }
        controls = controls.child(Button::new(("studio.shot", k)).ghost().compact()
            .label(label).tooltip(hint).accessibility_label(hint)
            .on_activate(v.studio.video.pending || v.studio.video.saving || k==1 && i==0 || k==2 && i+1==shots.len(),
              cx.listener(move |v,_,_,cx| {
                let shots=&mut v.studio.shots;
                if shots.get(i)!=Some(&(shot,secs)) {return;}
                let mut next=i;
                match k {
                    0=>shots[i].1=if secs==12 {4}else{secs+4},
                    1 if i>0=>{next=i-1;shots.swap(i,next);}
                    2 if i+1<shots.len()=>{next=i+1;shots.swap(i,next);}
                    3=>{shots.remove(i);next=i.min(shots.len().saturating_sub(1));}
                    _=>return,
                }
                v.studio.video.select(next);
                cx.notify();
              })));
    }
    controls = controls.child(div().flex_1());
    if shots.len() > 1 { controls = controls.child(div().text_xs().text_color(cx.theme().muted_foreground).child(format!("{}/12 · {}s",shots.len(),duration(shots)))); }
    let can_save = v.studio.video.output.is_some() && v.studio.video.rendered_shots == *shots;
    if !can_save {
    controls = controls.child(
        Button::new("studio.video.render")
            .rounded_full().tooltip("Render a silent MP4 from these clips")
            .label(if v.studio.video.pending {
                "Rendering…"
            } else {
                "Export MP4"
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
                    v.studio.video.note.clear();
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
                                        v.studio.video.note.clear();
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
    } else {
        controls = controls.child(Button::new("studio.video.save").primary().label("Save MP4")
            .on_activate(v.studio.video.saving, cx.listener(|v,_,w,cx| save(v,w,cx))));
    }
    body=body.child(controls);
    if !v.studio.video.note.is_empty(){body=body.child(v.studio.video.note.clone());}
    body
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
    fn animated_examples_have_motion() {
        for i in 0..CLIPS.len() {
            let frames=frames(i).unwrap();
            assert_ne!(frames[0].buffer(),frames[20].buffer());
        }
        assert_eq!(duration(&[(3,4),(7,12)]),16);
    }
    #[::core::prelude::v1::test]
    fn encodes_storyboard_with_windows_media_foundation() {
        let output = render_mp4(&[(0, 4)]).expect("Render a moving clip");
        assert_eq!(output.get(4..8), Some(b"ftyp".as_slice()));
        assert!(output.windows(4).any(|tag| tag == b"mdat"));
    }
    #[::core::prelude::v1::test]
    fn invalid_boards_cannot_render() {
        assert!(validate(&[]).is_err());
        assert!(validate(&[(8, 4)]).is_err());
        assert!(validate(&[(0, 0)]).is_err());
        assert!(validate(&vec![(0, 4); 13]).is_err());
        assert!(validate(&[(0, 4), (1, 8), (4, 12)]).is_ok());
    }
}
