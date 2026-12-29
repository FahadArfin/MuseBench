#[cfg(test)]
#[path = "work_document_export_test.rs"]
mod tests;
#[path="work_legacy_render.rs"]
pub(crate) mod legacy;
#[path = "work_xlsx.rs"]
pub(crate) mod xlsx;
#[path="work_motion_h264.rs"]
pub(crate) mod h264;
pub(crate) use h264::mp4_size_review;
#[path="work_scene_preview.rs"]
mod scene;
pub(crate) use scene::{presenter_audience_png,presenter_with_layouts,scene_with_transform,png as scene_preview,timed as frame_preview,board_png as template_preview};
#[path="work_media_probe.rs"]
mod media_probe;
#[path="work_audio_waveform.rs"]
pub(crate) mod waveform;
pub(crate) fn probe_selected_media(bytes:&[u8],ext:&str,current:&(impl Fn()->bool+Sync))->Result<(Option<(u32,u32)>,f64,Option<Vec<u8>>),String>{
    if ext=="wav"{return media_probe::probe(bytes,ext,current);}
    // Media Foundation owns this scoped MTA independently of the application's GPUI or dialog apartment.
    std::thread::scope(|scope|std::thread::Builder::new().name("Work source probe".into()).spawn_scoped(scope,||media_probe::probe(bytes,ext,current)).map_err(|_|"Windows could not start the media reader.")?.join().map_err(|_|"The Windows media reader ended early.")?)
}
#[path="work_video_container.rs"]
mod container;
pub(crate) fn probe_selected_movie(
    file: &std::fs::File, media: &str, len: u64, current: &(impl Fn() -> bool + Sync),
) -> Result<(Option<(u32,u32)>, f64, Option<Vec<u8>>), String> {
    std::thread::scope(|scope| {
        std::thread::Builder::new().name("Work movie probe".into())
            .spawn_scoped(scope, || media_probe::probe_movie(file, media, len, current))
            .map_err(|_| "Windows could not start the movie reader.")?
            .join().map_err(|_| "The Windows movie reader ended early.")?
    })
}
#[path="work_video_matroska.rs"]
mod matroska;
#[path="work_video_preview_audio.rs"]
pub(crate) mod preview_audio;
#[path="work_video_audio.rs"]
mod audio;
#[path="work_video_aac.rs"]
mod aac;
#[path = "work_movie_opus.rs"]
mod movie_opus;
pub(crate) fn extract_vorbis_soundtrack(
    file: std::fs::File, media: &str, current: &(impl Fn() -> bool + Sync),
) -> Result<(Vec<u8>, u32, u16), String> {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(45);
    let active = || current() && std::time::Instant::now() < deadline;
    if !active() {
        return Err("Soundtrack extraction cancelled".into());
    }
    let len = file.metadata().map_err(|_| "Soundtrack source unavailable")?.len();
    if !movie_opus::eligible(media, len) {
        return aac::vorbis::Audio::extract_pcm(file, media, &active);
    }
    // Keep the streaming Vorbis path, including recordings outside the stricter
    // movie import profile. Opus must pass the full movie inspection independently.
    let held = file.try_clone().map_err(|_| "Soundtrack handle unavailable")?;
    match aac::vorbis::Audio::extract_pcm(held, media, &active) {
        Err(error) if active() => movie_opus::extract(&file, len, media, deadline, &active, error),
        result => result,
    }
}
#[path="work_video_footage.rs"]
mod footage;
#[path="work_video_fonts.rs"]
mod fonts;
#[path="work_video_text.rs"]
mod text;
#[path="work_video_still.rs"]
mod video;
pub(crate) use video::playback as video_playback;
pub(crate) use video::render_movies;
#[path="work_motion_gif.rs"]
mod motion;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use musebench_core::work::document_print::source::{Format, Saved};
use std::{collections::BTreeSet, fs, os::windows::fs::OpenOptionsExt, path::PathBuf};
use windows::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
};

pub(crate) fn render_with_settings(saved:&Saved,format:Format,range:&str,options:&musebench_core::work::artboard_settings::Options)->Result<Vec<u8>,String>{
    render_current(saved,format,range,options,&||true)
}
pub(crate) fn render_current(saved:&Saved,format:Format,range:&str,options:&musebench_core::work::artboard_settings::Options,current:&(impl Fn()->bool+Sync))->Result<Vec<u8>,String>{
    match format {
        Format::VideoMp4 => video::render(saved,options,current),
        Format::MotionMp4 => motion::mp4(saved,options.width.unwrap_or(1280),options.height.unwrap_or(720),options.motion_fps.unwrap_or(30),current),
        Format::MotionGif => motion::render(saved,options.width.unwrap_or(720),options.height.unwrap_or(404),options.motion_fps.unwrap_or(15),current),
        Format::Pptx => crate::work_pptx::render(saved, range).map_err(String::from),
        Format::SlidePdf | Format::ArtboardPdf | Format::ArtboardPng | Format::ArtboardJpeg | Format::ArtboardWebp => {
            use crate::work_artboard_capture::{Encoding, Job};
            let encoding = match format {
                Format::ArtboardPng => Encoding::Png,
                Format::ArtboardJpeg => Encoding::Jpeg,
                Format::SlidePdf | Format::ArtboardPdf => Encoding::Pdf,
                _ => Encoding::Webp,
            };
            let job = Job::prepare(saved, encoding,options,range)?;
            std::thread::Builder::new()
                .name("Work artboard export".into())
                .spawn(move || {
                    let dir = PrivatePrint::create()?;
                    crate::work_pdf_render::render_artboard(&dir.path, &job)
                })
                .map_err(|_| "Windows artboard thread unavailable")?
                .join()
                .map_err(|_| "Windows artboard thread stopped")?
        }
        Format::Docx => crate::work_docx::render(saved, current).map_err(String::from),
        Format::Xlsx | Format::XlsxFormulas => xlsx::render(
            saved, format == Format::XlsxFormulas, current,
        ).map_err(String::from),
        Format::XlsxEditedFormulas => xlsx::render_edited(saved, current).map_err(String::from),
        Format::Pdf => {
            let layout=crate::work_docx::pdf_word_layout(saved,current)?;
            let html = saved
                .html_with_layout(|bytes| STANDARD.encode(bytes),Some(&layout))
                .map_err(|e| e.message)?;
            let range = page_range(range, html.pages)?;
            let output = std::thread::Builder::new()
                .name("Work document print".into())
                .spawn(move || {
                    let temp = PrivatePrint::create()?;
                    crate::work_pdf_render::print_document(&temp.path, html, range)
                })
                .map_err(|_| "Windows print thread unavailable")?;
            output.join().map_err(|_| "Windows print thread stopped")?
        }
    }
}
fn page_range(value: &str, count: usize) -> Result<String, String> {
    if value.is_empty() {
        return Ok(String::new());
    }
    if value.len() > 20000 || count == 0 {
        return Err("Choose a valid PDF page range.".into());
    }
    let mut pages = BTreeSet::new();
    for part in value.split(',') {
        let part = part.trim();
        let (start, end) = part.split_once('-').unwrap_or((part, part));
        let parse = |s: &str| {
            s.trim()
                .bytes()
                .all(|b| b.is_ascii_digit())
                .then(|| s.trim().parse::<usize>().ok())
                .flatten()
                .ok_or("Use page numbers such as 1-3,5.")
        };
        let (a, b) = (parse(start)?, parse(end)?);
        if a < 1 || b < a || b > count {
            return Err(format!("PDF pages must be between 1 and {count}."));
        }
        pages.extend(a..=b);
    }
    Ok(pages
        .into_iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join(","))
}
struct PrivatePrint {
    path: PathBuf,
    lease: Option<fs::File>,
}
impl PrivatePrint {
    fn create() -> Result<Self, String> {
        let temp = std::env::temp_dir()
            .canonicalize()
            .map_err(|_| "Private print directory unavailable")?;
        let mut salt = [0u8; 16];
        getrandom::fill(&mut salt).map_err(|_| "Private print name unavailable")?;
        let nonce = salt.iter().map(|v| format!("{v:02x}")).collect::<String>();
        let path = temp.join(format!("MuseBench-print-{nonce}"));
        fs::create_dir(&path).map_err(|_| "Private print directory creation failed")?;
        let lease = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).0)
            .open(&path)
            .map_err(|_| "Private print directory unavailable")?;
        Ok(Self {
            path,
            lease: Some(lease),
        })
    }
}
impl Drop for PrivatePrint {
    fn drop(&mut self) {
        // Release only our randomly reserved WebView directory after the controller closes.
        // Leave a still-open browser cache for Windows if its worker is shutting down.
        let cache = self.path.join("webview-profile");
        for _ in 0..8 {
            // The directory handle denies rename/deletion until cache cleanup completes.
            match fs::remove_dir_all(&cache) {
                Ok(()) => break,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
                Err(_) => std::thread::sleep(std::time::Duration::from_millis(50)),
            }
        }
        self.lease.take();
        let _ = fs::remove_dir(&self.path);
    }
}

// 128x96 black H.264 with a 48 kHz AAC sine starting at 250 ms.
// The source contains a leading empty edit and no B-frame reordering.
// Exercise production decoders without opening a playback device.
#[cfg(test)]
#[::core::prelude::v1::test]
fn iso_leading_edit_aligns_buffered_and_pinned_audio_and_waveforms() {
    use self::aac::{decode_original, Input, pcm_windows};
    use std::time::Instant;
    use musebench_core::work::waveform::Recipe;
    use std::{fs::File, sync::Arc, time::Duration};
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/leading-edit.mp4");
    let bytes = std::fs::read(&path).unwrap();
    let file = Arc::new(File::open(path).unwrap());
    let current = || true;
    let _mta = self::h264::Mta::open().unwrap();
    let movie = self::footage::movies::Original::open(
        file.clone(), "video/mp4", bytes.len() as u64, &current,
    ).unwrap();
    let mut ranges = pcm_windows::Windows::default();
    ranges.add(0., 0.7).unwrap();
    for source in [None, Some(&movie)] {
        let decoded = decode_original(&bytes, source, Input::Movie { video: true }, &ranges,
            512_000, Instant::now() + Duration::from_secs(15), &current).unwrap();
        assert_eq!((decoded.rate, decoded.channels), (48_000, 1));
        let onset = decoded.samples.chunks_exact(2)
            .position(|p| i16::from_le_bytes([p[0], p[1]]).unsigned_abs() > 500).unwrap();
        let start = decoded.delay + onset as f64 / decoded.rate as f64;
        assert!((start - 0.25).abs() < 0.002, "decoded onset {start}");
    }
    for recipe in [Recipe::ManagedMono, Recipe::SourceFirstChannel] {
        let buffered = self::waveform::decode(&bytes, "video/mp4", recipe, &current).unwrap();
        let pinned = self::waveform::decode_file(&file, "video/mp4", bytes.len() as u64, recipe, &current).unwrap();
        for wave in [buffered, pinned] {
            let onset = wave.peaks.iter().position(|peak| *peak > 0.02).unwrap();
            let start = wave.duration_seconds * onset as f64 / wave.peaks.len() as f64;
            assert!((start - 0.25).abs() < 0.01, "waveform onset {start}");
        }
    }
}
